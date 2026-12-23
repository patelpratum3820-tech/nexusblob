//! Universal Win32 Window Manager, Multi-Monitor Virtual Desktop & DPI helpers (Phase 1).
//!
//! Pure `extern "system"` FFI against `user32.dll` and `kernel32.dll` — zero extra crates,
//! builds 100% offline. Enforces [`crate::observe::is_blocked_system_exe`] before any
//! window manipulation action.

use crate::observe::is_blocked_system_exe;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;

const SW_MINIMIZE: i32 = 6;
const SW_MAXIMIZE: i32 = 3;
const SW_RESTORE: i32 = 9;
const WM_CLOSE: u32 = 0x0010;

const SM_XVIRTUALSCREEN: i32 = 76;
const SM_YVIRTUALSCREEN: i32 = 77;
const SM_CXVIRTUALSCREEN: i32 = 78;
const SM_CYVIRTUALSCREEN: i32 = 79;

const GWL_EXSTYLE: i32 = -20;
const WS_EX_TOOLWINDOW: i32 = 0x0000_0080;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point {
    x: i32,
    y: i32,
}

type EnumWindowsProc = extern "system" fn(hwnd: isize, lparam: isize) -> i32;

#[link(name = "user32")]
extern "system" {
    fn EnumWindows(lp_enum_func: EnumWindowsProc, lparam: isize) -> i32;
    fn IsWindowVisible(hwnd: isize) -> i32;
    fn IsWindow(hwnd: isize) -> i32;
    fn IsIconic(hwnd: isize) -> i32;
    fn IsZoomed(hwnd: isize) -> i32;
    fn GetForegroundWindow() -> isize;
    fn GetWindowTextW(hwnd: isize, lp_string: *mut u16, n_max_count: i32) -> i32;
    fn GetWindowTextLengthW(hwnd: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: isize, lpdw_process_id: *mut u32) -> u32;
    fn GetWindowRect(hwnd: isize, lp_rect: *mut Rect) -> i32;
    fn GetWindowLongW(hwnd: isize, n_index: i32) -> i32;
    fn SetForegroundWindow(hwnd: isize) -> i32;
    fn ShowWindow(hwnd: isize, n_cmd_show: i32) -> i32;
    fn MoveWindow(hwnd: isize, x: i32, y: i32, width: i32, height: i32, repaint: i32) -> i32;
    fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
    fn GetCursorPos(lp_point: *mut Point) -> i32;
    fn GetSystemMetrics(n_index: i32) -> i32;
    fn GetDpiForWindow(hwnd: isize) -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> isize;
    fn QueryFullProcessImageNameW(
        h_process: isize,
        dw_flags: u32,
        lp_exe_name: *mut u16,
        lpdw_size: *mut u32,
    ) -> i32;
    fn CloseHandle(h_object: isize) -> i32;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub pid: u32,
    pub title: String,
    pub exe_name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub is_minimized: bool,
    pub is_maximized: bool,
    pub is_foreground: bool,
    pub is_blocked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum WindowAction {
    Activate,
    Minimize,
    Maximize,
    Restore,
    Close,
    ResizeMove {
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VirtualDesktopBounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopInfo {
    pub cursor_x: Option<i32>,
    pub cursor_y: Option<i32>,
    pub virtual_desktop: VirtualDesktopBounds,
    pub dpi_scale_percent: u32,
}

fn process_exe_basename(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle == 0 {
        return String::new();
    }
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) };
    unsafe { CloseHandle(handle) };
    if ok == 0 || len == 0 {
        return String::new();
    }
    let full = OsString::from_wide(&buf[..len as usize])
        .to_string_lossy()
        .to_string();
    Path::new(&full)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string()
}

fn window_title(hwnd: isize) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len as usize) + 1];
    let copied = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if copied <= 0 {
        return String::new();
    }
    OsString::from_wide(&buf[..copied as usize])
        .to_string_lossy()
        .trim()
        .to_string()
}

extern "system" fn collect_window(hwnd: isize, lparam: isize) -> i32 {
    if hwnd == 0 || unsafe { IsWindowVisible(hwnd) } == 0 {
        return 1;
    }
    let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) };
    if (ex_style & WS_EX_TOOLWINDOW) != 0 {
        return 1;
    }
    let title = window_title(hwnd);
    if title.is_empty() {
        return 1;
    }
    let mut rect = Rect::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return 1;
    }
    let width = (rect.right - rect.left).max(0);
    let height = (rect.bottom - rect.top).max(0);
    if width == 0 && height == 0 {
        return 1;
    }
    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    let exe_name = process_exe_basename(pid);
    let fg = unsafe { GetForegroundWindow() };

    let list = unsafe { &mut *(lparam as *mut Vec<WindowInfo>) };
    list.push(WindowInfo {
        hwnd,
        pid,
        title,
        is_blocked: is_blocked_system_exe(&exe_name),
        exe_name,
        x: rect.left,
        y: rect.top,
        width,
        height,
        is_minimized: unsafe { IsIconic(hwnd) } != 0,
        is_maximized: unsafe { IsZoomed(hwnd) } != 0,
        is_foreground: hwnd == fg,
    });
    1
}

/// Enumerate all visible, titled top-level Windows desktop windows.
pub fn list_open_windows() -> Vec<WindowInfo> {
    let mut windows: Vec<WindowInfo> = Vec::new();
    let ptr = (&mut windows as *mut Vec<WindowInfo>) as isize;
    unsafe { EnumWindows(collect_window, ptr) };
    windows
}

/// Read the current global cursor position across all monitors.
pub fn cursor_position() -> Option<(i32, i32)> {
    let mut pt = Point::default();
    if unsafe { GetCursorPos(&mut pt) } != 0 {
        Some((pt.x, pt.y))
    } else {
        None
    }
}

/// Read the multi-monitor virtual desktop bounding rectangle.
pub fn virtual_desktop_bounds() -> VirtualDesktopBounds {
    let x = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let y = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1);
    let height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1);
    VirtualDesktopBounds {
        x,
        y,
        width,
        height,
    }
}

/// Read Windows DPI scaling percentage for a window (100, 125, 150, 200, ...).
pub fn dpi_scale_percent(hwnd: isize) -> u32 {
    if hwnd == 0 {
        return 100;
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        100
    } else {
        ((dpi as f64 / 96.0) * 100.0).round() as u32
    }
}

/// Snapshot live cursor position, multi-monitor bounds, and foreground DPI scale.
pub fn desktop_info() -> DesktopInfo {
    let cursor = cursor_position();
    let fg = unsafe { GetForegroundWindow() };
    DesktopInfo {
        cursor_x: cursor.map(|p| p.0),
        cursor_y: cursor.map(|p| p.1),
        virtual_desktop: virtual_desktop_bounds(),
        dpi_scale_percent: dpi_scale_percent(fg),
    }
}

/// Perform a guarded window management action on a valid, non-blocked window.
pub fn perform_window_action(hwnd: isize, action: &WindowAction) -> Result<(), String> {
    if hwnd == 0 || unsafe { IsWindow(hwnd) } == 0 {
        return Err("Target window handle is invalid or no longer open.".into());
    }
    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    let exe = process_exe_basename(pid);
    if is_blocked_system_exe(&exe) {
        return Err(format!(
            "Blocked window action on protected system executable '{exe}'."
        ));
    }

    match action {
        WindowAction::Activate => {
            if unsafe { IsIconic(hwnd) } != 0 {
                unsafe { ShowWindow(hwnd, SW_RESTORE) };
            }
            let ok = unsafe { SetForegroundWindow(hwnd) };
            if ok == 0 {
                return Err("Windows denied bringing the target window to the foreground.".into());
            }
            Ok(())
        }
        WindowAction::Minimize => {
            unsafe { ShowWindow(hwnd, SW_MINIMIZE) };
            Ok(())
        }
        WindowAction::Maximize => {
            unsafe { ShowWindow(hwnd, SW_MAXIMIZE) };
            Ok(())
        }
        WindowAction::Restore => {
            unsafe { ShowWindow(hwnd, SW_RESTORE) };
            Ok(())
        }
        WindowAction::Close => {
            let ok = unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
            if ok == 0 {
                return Err("Failed to post WM_CLOSE to target window.".into());
            }
            Ok(())
        }
        WindowAction::ResizeMove {
            x,
            y,
            width,
            height,
        } => {
            if *width < 120 || *height < 80 {
                return Err("Window resize dimensions must be at least 120x80.".into());
            }
            let bounds = virtual_desktop_bounds();
            let max_w = bounds.width + 200;
            let max_h = bounds.height + 200;
            if *width > max_w || *height > max_h {
                return Err("Window resize dimensions exceed virtual desktop bounds.".into());
            }
            let ok = unsafe { MoveWindow(hwnd, *x, *y, *width, *height, 1) };
            if ok == 0 {
                return Err("Win32 MoveWindow failed.".into());
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_desktop_and_dpi_are_valid() {
        let info = desktop_info();
        assert!(info.virtual_desktop.width >= 1);
        assert!(info.virtual_desktop.height >= 1);
        assert!(info.dpi_scale_percent >= 50 && info.dpi_scale_percent <= 500);
    }

    #[test]
    fn invalid_hwnd_is_rejected_safely() {
        assert!(perform_window_action(0, &WindowAction::Activate).is_err());
        assert!(perform_window_action(-1, &WindowAction::Close).is_err());
    }

    #[test]
    fn list_open_windows_never_panics() {
        let _ = list_open_windows();
    }
}
