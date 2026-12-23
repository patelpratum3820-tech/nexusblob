import React, { useEffect, useState } from 'react';
import { Keyboard, MousePointerClick, OctagonX, Play, RefreshCw, ShieldAlert } from 'lucide-react';
import { api } from '../../services/api';

interface ComputerStatus {
  enabled: boolean;
  emergency_stopped: boolean;
  screen_width: number;
  screen_height: number;
  foreground_window: { hwnd: number; pid: number; title: string; exe_name: string; blocked: boolean } | null;
  backend: string;
}

const COMPUTER_CONTROL_PREF_KEY = 'nexus_computer_control_enabled';
const AUTO_LOCK_MS = 15 * 60 * 1000; // Auto-lock armed mouse/keyboard control after 15 min idle

function readSavedControlEnabled(): boolean {
  try {
    return typeof localStorage !== 'undefined' && localStorage.getItem(COMPUTER_CONTROL_PREF_KEY) === '1';
  } catch {
    return false;
  }
}

function saveControlEnabled(enabled: boolean): void {
  try {
    if (typeof localStorage !== 'undefined') {
      localStorage.setItem(COMPUTER_CONTROL_PREF_KEY, enabled ? '1' : '0');
    }
  } catch {
    // Ignore storage errors
  }
}

export const ComputerControlCard: React.FC = () => {
  const [status, setStatus] = useState<ComputerStatus | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [x, setX] = useState('500');
  const [y, setY] = useState('400');
  const [textToType, setTextToType] = useState('');
  const [hotkey, setHotkey] = useState('Ctrl+L');
  const [busy, setBusy] = useState(false);

  const refresh = async (restoreSaved: boolean = false) => {
    try {
      let s = await api.computer.status();
      if (restoreSaved && !s.enabled && !s.emergency_stopped && readSavedControlEnabled()) {
        s = await api.computer.setEnabled(true);
      }
      setStatus(s);
      setError(null);
    } catch (err: any) {
      setStatus(null);
      setError(
        err?.message
          ? `Could not connect to Rust mouse/keyboard engine: ${err.message}`
          : 'Requires Rust backend (NEXUS_BACKEND_ENGINE=rust) running on port 8765.'
      );
    }
  };

  useEffect(() => {
    void refresh(true);
  }, []);

  useEffect(() => {
    if (!status?.enabled) return;
    const timer = setTimeout(() => {
      saveControlEnabled(false);
      void api.computer
        .setEnabled(false)
        .then((next) => {
          setStatus(next);
          setNotice('Mouse & keyboard control auto-locked after 15 minutes of inactivity.');
        })
        .catch(() => {});
    }, AUTO_LOCK_MS);
    return () => clearTimeout(timer);
  }, [status?.enabled, notice]);

  const runAction = async (fn: () => Promise<any>, okMessage: string) => {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await fn();
      setNotice(okMessage);
      await refresh();
    } catch (err: any) {
      setError(err?.message || 'Action failed.');
    } finally {
      setBusy(false);
    }
  };

  const toggleEnabled = () => {
    const next = !status?.enabled;
    saveControlEnabled(next);
    void runAction(
      () => api.computer.setEnabled(next),
      next ? 'Mouse & keyboard control ARMED (saved across restarts).' : 'Mouse & keyboard control turned OFF.'
    );
  };

  const triggerStop = () => {
    saveControlEnabled(false);
    void runAction(() => api.computer.emergencyStop(), 'Emergency Stop triggered. All input blocked.');
  };

  const resetStop = () => {
    void runAction(() => api.computer.resetStop(), 'Emergency Stop cleared. Toggle ON to resume.');
  };

  const parsedX = Math.max(0, Number.parseInt(x, 10) || 0);
  const parsedY = Math.max(0, Number.parseInt(y, 10) || 0);
  const parsedKeys = hotkey
    .split('+')
    .map((k) => k.trim())
    .filter(Boolean);

  return (
    <div className="vision-pill rounded-3xl p-5 space-y-4 nx-reveal">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="space-y-0.5">
          <div className="flex items-center gap-2 text-sm font-semibold text-spatial-ink">
            <MousePointerClick className="w-4 h-4 text-spatial-teal" />
            <span>Live Mouse &amp; Keyboard Control (Win32 SendInput)</span>
          </div>
          <p className="text-[11.5px] text-spatial-muted">
            {status
              ? `Screen ${status.screen_width}x${status.screen_height} · Backend: ${status.backend}${
                  status.foreground_window
                    ? ` · Active: ${status.foreground_window.exe_name}`
                    : ''
                }`
              : 'Requires Rust backend (nexus-api.exe) running.'}
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            onClick={() => void refresh()}
            className="p-2 rounded-full vision-field text-spatial-muted hover:text-spatial-ink"
            title="Refresh status"
          >
            <RefreshCw className="w-3.5 h-3.5" />
          </button>

          {status?.emergency_stopped ? (
            <button
              type="button"
              disabled={busy}
              onClick={resetStop}
              className="px-3.5 py-1.5 rounded-full bg-amber-500/15 text-spatial-amber border border-amber-500/30 text-xs font-semibold disabled:opacity-40 disabled:cursor-not-allowed"
            >
              Reset Stop
            </button>
          ) : (
            <button
              type="button"
              disabled={busy || !status}
              onClick={toggleEnabled}
              className={`px-3.5 py-1.5 rounded-full text-xs font-semibold transition-colors disabled:opacity-40 disabled:cursor-not-allowed ${
                status?.enabled
                  ? 'bg-emerald-500/15 text-spatial-green border border-emerald-500/30'
                  : 'bg-spatial-ink text-spatial-inv'
              }`}
            >
              {status?.enabled ? 'Armed (ON)' : 'Enable Control'}
            </button>
          )}

          <button
            type="button"
            disabled={busy || !status}
            onClick={triggerStop}
            className="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-full bg-red-500/15 hover:bg-red-500/25 text-spatial-red border border-red-500/30 text-xs font-semibold disabled:opacity-40 disabled:cursor-not-allowed"
          >
            <OctagonX className="w-3.5 h-3.5" />
            <span>Emergency Stop</span>
          </button>
        </div>
      </div>

      <div className="grid grid-cols-1 md:grid-cols-2 gap-3 text-xs">
        <div className="rounded-2xl vision-field p-3 space-y-2">
          <div className="font-semibold text-spatial-ink">Mouse Click, Move &amp; Scroll</div>
          <div className="flex flex-wrap items-center gap-2">
            <input
              type="number"
              value={x}
              onChange={(e) => setX(e.target.value)}
              placeholder="X"
              className="w-20 rounded-xl px-2.5 py-1 bg-black/[0.04] dark:bg-white/[0.06] text-spatial-ink"
            />
            <input
              type="number"
              value={y}
              onChange={(e) => setY(e.target.value)}
              placeholder="Y"
              className="w-20 rounded-xl px-2.5 py-1 bg-black/[0.04] dark:bg-white/[0.06] text-spatial-ink"
            />
            <button
              type="button"
              disabled={busy || !status?.enabled}
              onClick={() =>
                void runAction(
                  () => api.computer.act({ MouseMove: { x: parsedX, y: parsedY } }),
                  `Moved mouse to (${parsedX}, ${parsedY}).`
                )
              }
              className="px-2.5 py-1 rounded-full bg-black/[0.06] dark:bg-white/[0.08] font-medium disabled:opacity-40"
            >
              Move
            </button>
            <button
              type="button"
              disabled={busy || !status?.enabled}
              onClick={() =>
                void runAction(
                  () => api.computer.act({ MouseClick: { x: parsedX, y: parsedY, button: 'Left' } }),
                  `Left-clicked (${parsedX}, ${parsedY}).`
                )
              }
              className="px-2.5 py-1 rounded-full bg-spatial-ink text-spatial-inv font-medium disabled:opacity-40"
            >
              Click
            </button>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              disabled={busy || !status?.enabled}
              onClick={() =>
                void runAction(
                  () => api.computer.act({ MouseScroll: { delta_y: 240 } }),
                  'Scrolled up.'
                )
              }
              className="px-2.5 py-1 rounded-full bg-black/[0.06] dark:bg-white/[0.08] font-medium disabled:opacity-40"
            >
              Scroll Up
            </button>
            <button
              type="button"
              disabled={busy || !status?.enabled}
              onClick={() =>
                void runAction(
                  () => api.computer.act({ MouseScroll: { delta_y: -240 } }),
                  'Scrolled down.'
                )
              }
              className="px-2.5 py-1 rounded-full bg-black/[0.06] dark:bg-white/[0.08] font-medium disabled:opacity-40"
            >
              Scroll Down
            </button>
          </div>
        </div>

        <div className="rounded-2xl vision-field p-3 space-y-2">
          <div className="font-semibold text-spatial-ink inline-flex items-center gap-1.5">
            <Keyboard className="w-3.5 h-3.5 text-spatial-teal" />
            <span>Type Text &amp; Hotkeys</span>
          </div>
          <div className="flex items-center gap-2">
            <input
              type="text"
              value={textToType}
              onChange={(e) => setTextToType(e.target.value)}
              placeholder="Text to type into active window..."
              className="flex-1 min-w-0 rounded-xl px-2.5 py-1 bg-black/[0.04] dark:bg-white/[0.06] text-spatial-ink"
            />
            <button
              type="button"
              disabled={busy || !status?.enabled || !textToType}
              onClick={() =>
                void runAction(
                  () => api.computer.act({ TypeText: { text: textToType } }),
                  'Typed text into active window.'
                )
              }
              className="inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-spatial-ink text-spatial-inv font-medium disabled:opacity-40 shrink-0"
            >
              <Play className="w-3 h-3" />
              <span>Type</span>
            </button>
          </div>
          <div className="flex items-center gap-2">
            <input
              type="text"
              value={hotkey}
              onChange={(e) => setHotkey(e.target.value)}
              placeholder="e.g. Ctrl+L, Enter"
              className="flex-1 min-w-0 rounded-xl px-2.5 py-1 bg-black/[0.04] dark:bg-white/[0.06] text-spatial-ink"
            />
            <button
              type="button"
              disabled={busy || !status?.enabled || parsedKeys.length === 0}
              onClick={() =>
                void runAction(
                  () => api.computer.act({ Hotkey: { keys: parsedKeys } }),
                  `Sent hotkey: ${parsedKeys.join('+')}.`
                )
              }
              className="px-2.5 py-1 rounded-full bg-black/[0.06] dark:bg-white/[0.08] font-medium disabled:opacity-40 shrink-0"
            >
              Send Key
            </button>
          </div>
        </div>
      </div>

      {notice && <div className="text-[11.5px] text-spatial-green font-medium">{notice}</div>}
      {error && (
        <div className="text-[11.5px] text-spatial-red font-medium inline-flex items-center gap-1.5">
          <ShieldAlert className="w-3.5 h-3.5 shrink-0" />
          <span>{error}</span>
        </div>
      )}
    </div>
  );
};
