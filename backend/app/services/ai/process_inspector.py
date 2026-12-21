"""
Authoritative Windows/Host Process-Tree & Socket-Peer Attribution for Local Ollama.

Strict rules:
- Read-only inspection only: NEVER kills, terminates, or signals any external Ollama process.
- Fails closed (`process_identity_bound=False` / `worker_attribution_complete=False`) on
  proxies, containers, remote endpoints, PID replacement, permission denials, or ambiguous runners.
- Uses Win32 creation-time-verified lineage (`child.ppid == parent.pid` and `child.created_at >= parent.created_at`)
  so Windows PID reuse cannot falsely attribute unrelated processes.
"""
from __future__ import annotations

import ctypes
from ctypes import wintypes
import os
import socket
import struct
from typing import Any, Callable, Dict, List, Optional, Tuple


_OLLAMA_BINARY_NAMES = frozenset({
    "ollama.exe",
    "ollama",
    "ollama_llama_server.exe",
    "ollama_llama_server",
    "ollama-runner.exe",
    "ollama-runner",
})

_OLLAMA_RUNNER_NAMES = frozenset({
    "ollama_llama_server.exe",
    "ollama_llama_server",
    "ollama-runner.exe",
    "ollama-runner",
})


def is_ollama_binary_name(image_path_or_name: Optional[str]) -> bool:
    if not image_path_or_name:
        return False
    base = os.path.basename(image_path_or_name.strip()).lower()
    return base in _OLLAMA_BINARY_NAMES or base.startswith("ollama_llama_server")


def is_ollama_runner_name(image_path_or_name: Optional[str]) -> bool:
    if not image_path_or_name:
        return False
    base = os.path.basename(image_path_or_name.strip()).lower()
    return base in _OLLAMA_RUNNER_NAMES or base.startswith("ollama_llama_server")


def _filetime_to_int(ft: Any) -> int:
    return (int(ft.dwHighDateTime) << 32) | int(ft.dwLowDateTime)


def get_process_identity_win32(pid: int) -> Optional[Dict[str, Any]]:
    """
    Query exact Win32 creation time (100ns filetime integer) and full executable path for `pid`.
    Returns None if the process does not exist or cannot be inspected safely.
    """
    if os.name != "nt" or not isinstance(pid, int) or pid <= 0:
        return None
    PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
    k32 = ctypes.WinDLL("kernel32", use_last_error=True)

    class _FILETIME(ctypes.Structure):
        _fields_ = [("dwLowDateTime", wintypes.DWORD), ("dwHighDateTime", wintypes.DWORD)]

    handle = k32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, False, wintypes.DWORD(pid))
    if not handle:
        return None
    try:
        ct, et, kt, ut = _FILETIME(), _FILETIME(), _FILETIME(), _FILETIME()
        if not k32.GetProcessTimes(handle, ctypes.byref(ct), ctypes.byref(et), ctypes.byref(kt), ctypes.byref(ut)):
            return None
        created_at = _filetime_to_int(ct)
        # Ensure process hasn't already exited with exit time populated and handle still active
        STILL_ACTIVE = 259
        exit_code = wintypes.DWORD(0)
        if k32.GetExitCodeProcess(handle, ctypes.byref(exit_code)) and exit_code.value != STILL_ACTIVE:
            return None

        buf_len = wintypes.DWORD(512)
        buf = ctypes.create_unicode_buffer(buf_len.value)
        image_path = ""
        if k32.QueryFullProcessImageNameW(handle, 0, buf, ctypes.byref(buf_len)):
            image_path = buf.value
        if not image_path:
            return None
        return {
            "pid": pid,
            "created_at": created_at,
            "image_path": image_path,
            "image_name": os.path.basename(image_path).lower(),
        }
    finally:
        k32.CloseHandle(handle)


def lookup_loopback_peer_pid_win32(
    local_ip: str,
    local_port: int,
    remote_ip: str,
    remote_port: int,
) -> Optional[int]:
    """
    Query Windows kernel TCP table (GetExtendedTcpTable) for the exact ESTABLISHED server
    row matching `(server_ip=remote_ip, server_port=remote_port, client_ip=local_ip, client_port=local_port)`.
    Returns server owning PID strictly when a single unambiguous match exists.
    """
    if os.name != "nt":
        return None
    if local_ip not in ("127.0.0.1", "::1") or remote_ip not in ("127.0.0.1", "::1"):
        return None
    if ":" in local_ip or ":" in remote_ip:
        # Conservative IPv4-only table lookup unless IPv6 matches exact structure
        return _lookup_tcp6_peer_pid_win32(local_ip, local_port, remote_ip, remote_port)

    iphlp = ctypes.WinDLL("iphlpapi", use_last_error=True)
    AF_INET = 2
    TCP_TABLE_OWNER_PID_ALL = 5
    MIB_TCP_STATE_ESTAB = 5
    ERROR_INSUFFICIENT_BUFFER = 122

    class MIB_TCPROW_OWNER_PID(ctypes.Structure):
        _fields_ = [
            ("dwState", wintypes.DWORD),
            ("dwLocalAddr", wintypes.DWORD),
            ("dwLocalPort", wintypes.DWORD),
            ("dwRemoteAddr", wintypes.DWORD),
            ("dwRemotePort", wintypes.DWORD),
            ("dwOwningPid", wintypes.DWORD),
        ]

    size = wintypes.DWORD(0)
    ret = iphlp.GetExtendedTcpTable(None, ctypes.byref(size), False, AF_INET, TCP_TABLE_OWNER_PID_ALL, 0)
    if ret != ERROR_INSUFFICIENT_BUFFER or size.value <= 0:
        return None

    buf = (ctypes.c_ubyte * (size.value + 1024))()
    size2 = wintypes.DWORD(len(buf))
    ret = iphlp.GetExtendedTcpTable(buf, ctypes.byref(size2), False, AF_INET, TCP_TABLE_OWNER_PID_ALL, 0)
    if ret != 0:
        return None

    num_entries = struct.unpack_from("<I", bytes(buf[:4]), 0)[0]
    row_size = ctypes.sizeof(MIB_TCPROW_OWNER_PID)
    want_server_addr = struct.unpack("<I", socket.inet_aton(remote_ip))[0]
    want_client_addr = struct.unpack("<I", socket.inet_aton(local_ip))[0]
    want_server_port_net = socket.htons(remote_port)
    want_client_port_net = socket.htons(local_port)

    matches: List[int] = []
    offset = 4
    for _ in range(num_entries):
        if offset + row_size > size2.value:
            break
        row = MIB_TCPROW_OWNER_PID.from_buffer_copy(bytes(buf[offset : offset + row_size]))
        offset += row_size
        if row.dwState != MIB_TCP_STATE_ESTAB:
            continue
        if (
            row.dwLocalAddr == want_server_addr
            and (row.dwLocalPort & 0xFFFF) == want_server_port_net
            and row.dwRemoteAddr == want_client_addr
            and (row.dwRemotePort & 0xFFFF) == want_client_port_net
        ):
            matches.append(int(row.dwOwningPid))

    if len(matches) != 1 or matches[0] <= 0:
        return None
    return matches[0]


def _lookup_tcp6_peer_pid_win32(
    local_ip: str,
    local_port: int,
    remote_ip: str,
    remote_port: int,
) -> Optional[int]:
    if os.name != "nt":
        return None
    iphlp = ctypes.WinDLL("iphlpapi", use_last_error=True)
    AF_INET6 = 23
    TCP_TABLE_OWNER_PID_ALL = 5
    MIB_TCP_STATE_ESTAB = 5
    ERROR_INSUFFICIENT_BUFFER = 122

    class MIB_TCP6ROW_OWNER_PID(ctypes.Structure):
        _fields_ = [
            ("ucLocalAddr", ctypes.c_ubyte * 16),
            ("dwLocalScopeId", wintypes.DWORD),
            ("dwLocalPort", wintypes.DWORD),
            ("ucRemoteAddr", ctypes.c_ubyte * 16),
            ("dwRemoteScopeId", wintypes.DWORD),
            ("dwRemotePort", wintypes.DWORD),
            ("dwState", wintypes.DWORD),
            ("dwOwningPid", wintypes.DWORD),
        ]

    size = wintypes.DWORD(0)
    ret = iphlp.GetExtendedTcpTable(None, ctypes.byref(size), False, AF_INET6, TCP_TABLE_OWNER_PID_ALL, 0)
    if ret != ERROR_INSUFFICIENT_BUFFER or size.value <= 0:
        return None

    buf = (ctypes.c_ubyte * (size.value + 1024))()
    size2 = wintypes.DWORD(len(buf))
    ret = iphlp.GetExtendedTcpTable(buf, ctypes.byref(size2), False, AF_INET6, TCP_TABLE_OWNER_PID_ALL, 0)
    if ret != 0:
        return None

    num_entries = struct.unpack_from("<I", bytes(buf[:4]), 0)[0]
    row_size = ctypes.sizeof(MIB_TCP6ROW_OWNER_PID)
    want_server_addr = socket.inet_pton(socket.AF_INET6, remote_ip)
    want_client_addr = socket.inet_pton(socket.AF_INET6, local_ip)
    want_server_port_net = socket.htons(remote_port)
    want_client_port_net = socket.htons(local_port)

    matches: List[int] = []
    offset = 4
    for _ in range(num_entries):
        if offset + row_size > size2.value:
            break
        row = MIB_TCP6ROW_OWNER_PID.from_buffer_copy(bytes(buf[offset : offset + row_size]))
        offset += row_size
        if row.dwState != MIB_TCP_STATE_ESTAB:
            continue
        if (
            bytes(row.ucLocalAddr) == want_server_addr
            and (row.dwLocalPort & 0xFFFF) == want_server_port_net
            and bytes(row.ucRemoteAddr) == want_client_addr
            and (row.dwRemotePort & 0xFFFF) == want_client_port_net
        ):
            matches.append(int(row.dwOwningPid))

    if len(matches) != 1 or matches[0] <= 0:
        return None
    return matches[0]


def enumerate_processes_win32() -> Optional[List[Dict[str, Any]]]:
    """
    Enumerate live Windows processes with PID, PPID, exe name, full path (if accessible),
    and creation timestamp (`created_at`). Returns None if snapshot itself fails.
    """
    if os.name != "nt":
        return None
    k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    TH32CS_SNAPPROCESS = 0x00000002
    INVALID_HANDLE_VALUE = ctypes.c_void_p(-1).value

    class PROCESSENTRY32W(ctypes.Structure):
        _fields_ = [
            ("dwSize", wintypes.DWORD),
            ("cntUsage", wintypes.DWORD),
            ("th32ProcessID", wintypes.DWORD),
            ("th32DefaultHeapID", ctypes.POINTER(ctypes.c_ulong)),
            ("th32ModuleID", wintypes.DWORD),
            ("cntThreads", wintypes.DWORD),
            ("th32ParentProcessID", wintypes.DWORD),
            ("pcPriClassBase", ctypes.c_long),
            ("dwFlags", wintypes.DWORD),
            ("szExeFile", wintypes.WCHAR * 260),
        ]

    snap = k32.CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
    if not snap or snap == INVALID_HANDLE_VALUE:
        return None
    entries: List[Dict[str, Any]] = []
    try:
        pe = PROCESSENTRY32W()
        pe.dwSize = ctypes.sizeof(PROCESSENTRY32W)
        ok = k32.Process32FirstW(snap, ctypes.byref(pe))
        while ok:
            pid = int(pe.th32ProcessID)
            ppid = int(pe.th32ParentProcessID)
            exe_name = (pe.szExeFile or "").strip().lower()
            ident = get_process_identity_win32(pid) if pid > 0 else None
            entries.append({
                "pid": pid,
                "ppid": ppid,
                "exe_name": exe_name,
                "image_path": ident["image_path"] if ident else "",
                "created_at": ident["created_at"] if ident else None,
                "accessible": ident is not None,
            })
            ok = k32.Process32NextW(snap, ctypes.byref(pe))
    finally:
        k32.CloseHandle(snap)
    return entries


class OllamaProcessInspector:
    """
    Encapsulates OS-level socket peer binding and runner descendant verification.
    Supports clean dependency injection for deterministic unit testing.
    """

    def __init__(
        self,
        peer_lookup_fn: Optional[Callable[[str, int, str, int], Optional[int]]] = None,
        proc_identity_fn: Optional[Callable[[int], Optional[Dict[str, Any]]]] = None,
        snapshot_fn: Optional[Callable[[], Optional[List[Dict[str, Any]]]]] = None,
    ):
        self._peer_lookup = peer_lookup_fn or lookup_loopback_peer_pid_win32
        self._proc_identity = proc_identity_fn or get_process_identity_win32
        self._snapshot = snapshot_fn or enumerate_processes_win32

    def bind_socket_and_tree(
        self,
        local_ip: str,
        local_port: int,
        remote_ip: str,
        remote_port: int,
        prior_listener: Optional[Dict[str, Any]] = None,
    ) -> Dict[str, Any]:
        """
        Verify exact process owning `ESTABLISHED` loopback socket `(local_ip, local_port) -> (remote_ip, remote_port)`
        and capture its creation-time-verified inference runner descendants.
        """
        if local_ip not in ("127.0.0.1", "::1") or remote_ip not in ("127.0.0.1", "::1"):
            return self._unbound_result("Non-loopback or remote upstream endpoint cannot prove local process ownership.")

        pid = self._peer_lookup(local_ip, int(local_port), remote_ip, int(remote_port))
        if not pid or pid <= 0:
            return self._unbound_result("Unable to resolve an unambiguous ESTABLISHED loopback peer PID.")

        ident = self._proc_identity(pid)
        if not ident:
            return self._unbound_result(f"Connected peer PID {pid} is inaccessible or terminated.")

        if not is_ollama_binary_name(ident.get("image_path") or ident.get("image_name")):
            return self._unbound_result(
                f"Connected peer '{ident.get('image_name') or 'unknown'}' (PID {pid}) is not a direct Ollama binary "
                "(likely proxied or containerized)."
            )

        if prior_listener:
            if (
                prior_listener.get("pid") != ident["pid"]
                or prior_listener.get("created_at") != ident["created_at"]
            ):
                return {
                    **self._unbound_result(
                        f"Daemon replacement detected between discovery (PID {prior_listener.get('pid')}) "
                        f"and transmission (PID {ident['pid']})."
                    ),
                    "daemon_replaced": True,
                }

        listener_rec = {
            "pid": ident["pid"],
            "created_at": ident["created_at"],
            "image": ident.get("image_name") or os.path.basename(ident.get("image_path", "")),
        }
        tree = self.inspect_worker_tree(listener_rec)
        return {
            "process_identity_bound": True,
            "daemon_replaced": False,
            "listener": listener_rec,
            "worker_attribution_complete": tree["worker_attribution_complete"],
            "workers": tree["workers"],
            "attribution_reason": tree["reason"],
        }

    def inspect_worker_tree(self, listener_rec: Dict[str, Any]) -> Dict[str, Any]:
        """
        Capture creation-time-verified descendant Ollama workers of `listener_rec`.
        Marks `worker_attribution_complete=False` if snapshot fails, any Ollama process is
        inaccessible (`created_at is None`), or an unattributed runner exists on the host.
        """
        procs = self._snapshot()
        if procs is None:
            return {
                "worker_attribution_complete": False,
                "workers": [],
                "reason": "Process snapshot unavailable on current host.",
            }

        listener_pid = int(listener_rec["pid"])
        listener_ct = listener_rec.get("created_at")
        if listener_ct is None:
            return {
                "worker_attribution_complete": False,
                "workers": [],
                "reason": "Listener creation timestamp missing.",
            }

        by_pid: Dict[int, Dict[str, Any]] = {}
        for p in procs:
            pid = int(p.get("pid") or 0)
            if pid > 0:
                by_pid[pid] = p

        # Confirm recorded listener itself still matches exact creation_at
        live_listener = by_pid.get(listener_pid)
        if not live_listener or live_listener.get("created_at") != listener_ct:
            return {
                "worker_attribution_complete": False,
                "workers": [],
                "reason": "Listener exited or PID was reused during worker inspection.",
            }

        # Creation-time-verified BFS for descendant processes anchored to (listener_pid, listener_ct)
        verified_tree: Dict[int, int] = {listener_pid: int(listener_ct)}
        workers: List[Dict[str, Any]] = []
        changed = True
        while changed:
            changed = False
            for p in procs:
                pid = int(p.get("pid") or 0)
                ppid = int(p.get("ppid") or 0)
                ct = p.get("created_at")
                if pid <= 0 or pid in verified_tree or ppid not in verified_tree:
                    continue
                if ct is None:
                    # Descendant cannot verify creation timestamp -> fail closed
                    return {
                        "worker_attribution_complete": False,
                        "workers": [],
                        "reason": f"Descendant PID {pid} creation timestamp inaccessible.",
                    }
                parent_ct = verified_tree[ppid]
                if int(ct) < int(parent_ct):
                    # Parent PID was reused; this process is NOT a true descendant
                    continue
                verified_tree[pid] = int(ct)
                changed = True
                exe = (p.get("image_path") or p.get("exe_name") or "").lower()
                if is_ollama_binary_name(exe):
                    workers.append({
                        "pid": pid,
                        "created_at": int(ct),
                        "image": os.path.basename(exe),
                    })

        # Check all host Ollama-like processes to ensure zero inaccessible or ambiguous runners exist
        for p in procs:
            pid = int(p.get("pid") or 0)
            exe_raw = p.get("image_path") or p.get("exe_name") or ""
            if not is_ollama_binary_name(exe_raw):
                continue
            if not p.get("accessible") or p.get("created_at") is None:
                return {
                    "worker_attribution_complete": False,
                    "workers": workers,
                    "reason": f"Ollama process PID {pid} is inaccessible; cannot prove worker isolation.",
                }
            if pid not in verified_tree:
                return {
                    "worker_attribution_complete": False,
                    "workers": workers,
                    "reason": f"Unattributed Ollama process PID {pid} ({os.path.basename(exe_raw)}) present outside verified listener tree.",
                }

        return {
            "worker_attribution_complete": True,
            "workers": workers,
            "reason": "verified",
        }

    def verify_upstream_terminated(self, record: Dict[str, Any]) -> Tuple[bool, str]:
        """
        Strict startup recovery verification:
        Clears ONLY when process_identity_bound AND worker_attribution_complete are True,
        recorded listener + all recorded workers have exited (by PID + creation_at),
        AND no surviving/unattributed Ollama runners remain on the host.
        """
        if not record.get("process_identity_bound"):
            return (
                False,
                "Upstream process ownership was not bound reliably before shutdown; quarantine retained.",
            )
        if not record.get("worker_attribution_complete"):
            return (
                False,
                "Inference runner worker ownership could not be established completely; quarantine retained.",
            )

        listener = record.get("listener")
        if not isinstance(listener, dict) or not listener.get("pid") or listener.get("created_at") is None:
            return (False, "Recorded listener identity metadata is incomplete; quarantine retained.")

        procs = self._snapshot()
        if procs is None:
            return (False, "Process snapshot unavailable during startup recovery; failing closed.")

        by_pid: Dict[int, Dict[str, Any]] = {}
        for p in procs:
            pid = int(p.get("pid") or 0)
            if pid > 0:
                by_pid[pid] = p

        # 1. Verify recorded listener terminated (exact PID + created_at)
        l_pid = int(listener["pid"])
        l_ct = int(listener["created_at"])
        live_l = by_pid.get(l_pid)
        if live_l and live_l.get("created_at") == l_ct:
            return (
                False,
                f"Recorded Ollama listener PID {l_pid} is still running; previous operation may still be active.",
            )

        # 2. Verify EVERY recorded worker terminated (exact PID + created_at)
        for w in record.get("workers") or []:
            if not isinstance(w, dict) or not w.get("pid") or w.get("created_at") is None:
                return (False, "Malformed recorded worker entry; quarantine retained.")
            w_pid = int(w["pid"])
            w_ct = int(w["created_at"])
            live_w = by_pid.get(w_pid)
            if live_w and live_w.get("created_at") == w_ct:
                return (
                    False,
                    f"Recorded Ollama inference worker PID {w_pid} is still alive after listener exit.",
                )

        # 3. Inspect ALL remaining host Ollama processes:
        # Never assume an unverified Ollama process is harmless after listener death, because modern
        # Ollama runners can share `ollama.exe` or `ollama_llama_server.exe` and outlive their parent.
        for p in procs:
            pid = int(p.get("pid") or 0)
            ppid = int(p.get("ppid") or 0)
            ct = p.get("created_at")
            exe_raw = p.get("image_path") or p.get("exe_name") or ""
            if not is_ollama_binary_name(exe_raw):
                continue
            if not p.get("accessible") or ct is None:
                return (
                    False,
                    f"Inaccessible Ollama process PID {pid} on host; cannot rule out active worker.",
                )
            if is_ollama_runner_name(exe_raw):
                return (
                    False,
                    f"Surviving Ollama inference runner PID {pid} ({os.path.basename(exe_raw)}) remains active.",
                )
            if ppid == l_pid or int(ct) <= l_ct:
                return (
                    False,
                    f"Ollama process PID {pid} ({os.path.basename(exe_raw)}) predates or descends from the previous listener.",
                )

        return (True, "All bound listener and inference runner processes verified terminated.")

    @staticmethod
    def _unbound_result(reason: str) -> Dict[str, Any]:
        return {
            "process_identity_bound": False,
            "daemon_replaced": False,
            "listener": None,
            "worker_attribution_complete": False,
            "workers": [],
            "attribution_reason": reason,
        }
