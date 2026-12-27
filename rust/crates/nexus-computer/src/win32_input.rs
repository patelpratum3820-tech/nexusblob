//! Real Win32 `SendInput` backend for mouse & keyboard control on Windows.
//!
//! Uses direct `extern "system"` FFI against `user32.dll` and `kernel32.dll` so
//! `nexus-computer` requires zero extra external crates and builds completely offline.
//!
//! All calls are executed strictly through [`crate::input::ControlledInputEngine`]
//! after Emergency Stop, unlocked desktop, foreground window binding, blocked-exe,
//! per-session opt-in, dangerous-hotkey, bounds, and idempotency checks.

use crate::input::{InputBackend, InputCommand, MouseButton};
use crate::observe::WindowSnapshot;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;

const INPUT_MOUSE: u32 = 0;
const INPUT_KEYBOARD: u32 = 1;

const MOUSEEVENTF_LEFTDOWN: u32 = 0x0002;
const MOUSEEVENTF_LEFTUP: u32 = 0x0004;
const MOUSEEVENTF_RIGHTDOWN: u32 = 0x0008;
const MOUSEEVENTF_RIGHTUP: u32 = 0x0010;
const MOUSEEVENTF_MIDDLEDOWN: u32 = 0x0020;
const MOUSEEVENTF_MIDDLEUP: u32 = 0x0040;
const MOUSEEVENTF_WHEEL: u32 = 0x0800;
const MOUSEEVENTF_HWHEEL: u32 = 0x01000;

/// Send a horizontal scroll wheel event (positive = right, negative = left).
pub fn scroll_horizontal(delta_x: i32) -> Result<(), String> {
    let clamped = delta_x.clamp(-1200, 1200);
    if clamped == 0 {
        return Ok(());
    }
    let inp = mouse_input(MOUSEEVENTF_HWHEEL, clamped as u32);
    let sent = unsafe { SendInput(1, &inp, std::mem::size_of::<INPUT>() as i32) };
    if sent != 1 {
        return Err("Win32 SendInput failed for horizontal scroll.".into());
    }
    Ok(())
}

const KEYEVENTF_KEYUP: u32 = 0x0002;
const KEYEVENTF_UNICODE: u32 = 0x0004;

const SM_CXSCREEN: i32 = 0;
const SM_CYSCREEN: i32 = 1;

const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const DESKTOP_SWITCHDESKTOP: u32 = 0x0100;

#[allow(clippy::upper_case_acronyms)]
#[repr(C)]
#[derive(Clone, Copy)]
struct MOUSEINPUT {
    dx: i32,
    dy: i32,
    mouse_data: u32,
    dw_flags: u32,
    time: u32,
    dw_extra_info: usize,
}

#[allow(clippy::upper_case_acronyms)]
#[repr(C)]
#[derive(Clone, Copy)]
struct KEYBDINPUT {
    w_vk: u16,
    w_scan: u16,
    dw_flags: u32,
    time: u32,
    dw_extra_info: usize,
}

#[allow(clippy::upper_case_acronyms)]
#[repr(C)]
#[derive(Clone, Copy)]
struct HARDWAREINPUT {
    u_msg: u32,
    w_param_l: u16,
    w_param_h: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
union INPUT_UNION {
    mi: MOUSEINPUT,
    ki: KEYBDINPUT,
    hi: HARDWAREINPUT,
}

#[allow(clippy::upper_case_acronyms)]
#[repr(C)]
#[derive(Clone, Copy)]
struct INPUT {
    r#type: u32,
    u: INPUT_UNION,
}

#[link(name = "user32")]
extern "system" {
    fn SendInput(c_inputs: u32, p_inputs: *const INPUT, cb_size: i32) -> u32;
    fn SetCursorPos(x: i32, y: i32) -> i32;
    fn GetSystemMetrics(n_index: i32) -> i32;
    fn GetForegroundWindow() -> isize;
    fn GetWindowTextW(hwnd: isize, lp_string: *mut u16, n_max_count: i32) -> i32;
    fn GetWindowThreadProcessId(hwnd: isize, lpdw_process_id: *mut u32) -> u32;
    fn OpenInputDesktop(dw_flags: u32, f_inherit: i32, dw_desired_access: u32) -> isize;
    fn CloseDesktop(h_desktop: isize) -> i32;
    fn GetAsyncKeyState(v_key: i32) -> i16;
}

const VK_ESCAPE: i32 = 0x1B;
pub const VK_VOLUME_MUTE: u16 = 0xAD;
pub const VK_MEDIA_NEXT_TRACK: u16 = 0xB0;
pub const VK_MEDIA_PREV_TRACK: u16 = 0xB1;
pub const VK_MEDIA_PLAY_PAUSE: u16 = 0xB3;

/// Explicit allowlist mapping semantic media control IDs to Win32 virtual keys.
/// Returns `None` for any unmapped or arbitrary key name.
pub fn map_media_control_to_vk(control_id: &str) -> Option<u16> {
    match control_id.trim().to_ascii_lowercase().as_str() {
        "play_pause" | "play" | "pause" => Some(VK_MEDIA_PLAY_PAUSE),
        "next" | "next_track" => Some(VK_MEDIA_NEXT_TRACK),
        "previous" | "prev" | "prev_track" | "previous_track" => Some(VK_MEDIA_PREV_TRACK),
        "mute" | "volume_mute" => Some(VK_VOLUME_MUTE),
        _ => None,
    }
}

/// Dispatch an allowlisted Win32 hardware media key (`KEYEVENTF_EXTENDEDKEY` down + up).
/// Always checks both `is_stopped` (EmergencyStop) and physical `VK_ESCAPE` before sending input.
pub fn send_media_key<F: Fn() -> bool>(control_id: &str, is_stopped: F) -> Result<u16, String> {
    if is_stopped() || poll_escape_pressed() {
        return Err("Emergency stop is active; media key blocked.".into());
    }
    let vk = map_media_control_to_vk(control_id)
        .ok_or_else(|| format!("Media control '{}' is not in the explicit allowlist.", control_id))?;
    const KEYEVENTF_EXTENDEDKEY: u32 = 0x0001;
    let down = INPUT {
        r#type: INPUT_KEYBOARD,
        u: INPUT_UNION {
            ki: KEYBDINPUT {
                w_vk: vk,
                w_scan: 0,
                dw_flags: KEYEVENTF_EXTENDEDKEY,
                time: 0,
                dw_extra_info: 0,
            },
        },
    };
    let up = INPUT {
        r#type: INPUT_KEYBOARD,
        u: INPUT_UNION {
            ki: KEYBDINPUT {
                w_vk: vk,
                w_scan: 0,
                dw_flags: KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP,
                time: 0,
                dw_extra_info: 0,
            },
        },
    };
    let sent_down = unsafe { SendInput(1, &down, std::mem::size_of::<INPUT>() as i32) };
    if sent_down != 1 {
        return Err("Win32 SendInput failed for media key press.".into());
    }
    let sent_up = unsafe { SendInput(1, &up, std::mem::size_of::<INPUT>() as i32) };
    if sent_up != 1 {
        return Err("Win32 SendInput failed for media key release.".into());
    }
    Ok(vk)
}

/// Non-blocking poll for physical ESC key press (only called while computer control is Armed).
/// Avoids installing a global keyboard hook that could interfere with normal typing.
pub fn poll_escape_pressed() -> bool {
    let state = unsafe { GetAsyncKeyState(VK_ESCAPE) };
    (state as u16 & 0x8000) != 0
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

fn mouse_input(dw_flags: u32, mouse_data: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        u: INPUT_UNION {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouse_data,
                dw_flags,
                time: 0,
                dw_extra_info: 0,
            },
        },
    }
}

fn vk_input(vk: u16, key_up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        u: INPUT_UNION {
            ki: KEYBDINPUT {
                w_vk: vk,
                w_scan: 0,
                dw_flags: if key_up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dw_extra_info: 0,
            },
        },
    }
}

fn unicode_input(code_unit: u16, key_up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        u: INPUT_UNION {
            ki: KEYBDINPUT {
                w_vk: 0,
                w_scan: code_unit,
                dw_flags: KEYEVENTF_UNICODE | if key_up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dw_extra_info: 0,
            },
        },
    }
}

fn send_inputs(inputs: &[INPUT]) -> Result<(), String> {
    if inputs.is_empty() {
        return Ok(());
    }
    let count = inputs.len() as u32;
    let size = std::mem::size_of::<INPUT>() as i32;
    let sent = unsafe { SendInput(count, inputs.as_ptr(), size) };
    if sent != count {
        return Err(format!("Win32 SendInput sent {sent}/{count} events."));
    }
    Ok(())
}

/// Returns primary display resolution `(width, height)` in pixels.
pub fn primary_screen_size() -> (i32, i32) {
    let w = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let h = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    (w.max(1), h.max(1))
}

/// Returns `true` when an interactive user input desktop is currently accessible (unlocked).
pub fn is_desktop_unlocked() -> bool {
    let hdesk = unsafe { OpenInputDesktop(0, 0, DESKTOP_SWITCHDESKTOP) };
    if hdesk == 0 {
        return false;
    }
    unsafe {
        let _ = CloseDesktop(hdesk);
    }
    true
}

/// Captures metadata for the currently active foreground window.
pub fn capture_foreground_window() -> Result<WindowSnapshot, String> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd == 0 {
        return Err("No active foreground window detected.".to_string());
    }

    let mut title_buf = [0u16; 512];
    let title_len = unsafe { GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32) };
    let title = if title_len > 0 {
        OsString::from_wide(&title_buf[..title_len as usize])
            .to_string_lossy()
            .into_owned()
    } else {
        String::new()
    };

    let mut pid: u32 = 0;
    unsafe {
        let _ = GetWindowThreadProcessId(hwnd, &mut pid);
    }

    let mut exe_name = String::new();
    if pid != 0 {
        let hproc = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if hproc != 0 {
            let mut path_buf = [0u16; 1024];
            let mut size = path_buf.len() as u32;
            let ok = unsafe {
                QueryFullProcessImageNameW(hproc, 0, path_buf.as_mut_ptr(), &mut size)
            };
            unsafe {
                let _ = CloseHandle(hproc);
            }
            if ok != 0 && size > 0 {
                let full_path = OsString::from_wide(&path_buf[..size as usize])
                    .to_string_lossy()
                    .into_owned();
                exe_name = Path::new(&full_path)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or(full_path);
            }
        }
    }

    if exe_name.is_empty() {
        exe_name = "unknown.exe".to_string();
    }

    Ok(WindowSnapshot::new(hwnd as u64, pid, title, exe_name))
}

fn map_key_name_to_vk(key: &str) -> Result<u16, String> {
    let k = key.trim().to_ascii_lowercase();
    let vk: u16 = match k.as_str() {
        "ctrl" | "control" => 0x11,
        "alt" | "menu" => 0x12,
        "shift" => 0x10,
        "win" | "super" | "meta" | "lwin" => 0x5B,
        "enter" | "return" => 0x0D,
        "tab" => 0x09,
        "esc" | "escape" => 0x1B,
        "space" | " " => 0x20,
        "backspace" | "bksp" => 0x08,
        "delete" | "del" => 0x2E,
        "insert" | "ins" => 0x2D,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" | "pgup" => 0x21,
        "pagedown" | "pgdn" => 0x22,
        "left" | "arrowleft" => 0x25,
        "up" | "arrowup" => 0x26,
        "right" | "arrowright" => 0x27,
        "down" | "arrowdown" => 0x28,
        "f1" => 0x70,
        "f2" => 0x71,
        "f3" => 0x72,
        "f4" => 0x73,
        "f5" => 0x74,
        "f6" => 0x75,
        "f7" => 0x76,
        "f8" => 0x77,
        "f9" => 0x78,
        "f10" => 0x79,
        "f11" => 0x7A,
        "f12" => 0x7B,
        s if s.len() == 1 => {
            let b = s.as_bytes()[0];
            if b.is_ascii_lowercase() {
                (b.to_ascii_uppercase()) as u16
            } else if b.is_ascii_digit() {
                b as u16
            } else {
                return Err(format!("Unsupported hotkey character: '{key}'"));
            }
        }
        _ => return Err(format!("Unsupported hotkey name: '{key}'")),
    };
    Ok(vk)
}

/// Live Windows `InputBackend` backed by Win32 `SetCursorPos` + `SendInput`.
#[derive(Default)]
pub struct Win32InputBackend {
    emergency_stop: Option<crate::EmergencyStop>,
}

impl Win32InputBackend {
    pub fn new() -> Self {
        Self { emergency_stop: None }
    }

    pub fn with_emergency_stop(stop: crate::EmergencyStop) -> Self {
        Self {
            emergency_stop: Some(stop),
        }
    }

    fn check_stop(&self) -> Result<(), String> {
        if let Some(ref stop) = self.emergency_stop {
            if stop.is_stopped() {
                return Err("Emergency stop triggered mid-typing.".to_string());
            }
        }
        // Physical ESC key (VK_ESCAPE = 0x1B) high bit indicates currently pressed.
        let esc_down = unsafe { GetAsyncKeyState(0x1B) < 0 };
        if esc_down {
            if let Some(ref stop) = self.emergency_stop {
                stop.trigger();
            }
            return Err("Emergency stop (ESC) triggered mid-typing.".to_string());
        }
        Ok(())
    }
}

impl InputBackend for Win32InputBackend {
    fn dispatch(&self, command: &InputCommand) -> Result<(), String> {
        match command {
            InputCommand::MouseMove { x, y } => {
                let ok = unsafe { SetCursorPos(*x, *y) };
                if ok == 0 {
                    return Err(format!("SetCursorPos({x}, {y}) failed."));
                }
                Ok(())
            }
            InputCommand::MouseClick { x, y, button } => {
                let ok = unsafe { SetCursorPos(*x, *y) };
                if ok == 0 {
                    return Err(format!("SetCursorPos({x}, {y}) failed."));
                }
                let (down, up) = match button {
                    MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
                    MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
                    MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
                };
                send_inputs(&[mouse_input(down, 0), mouse_input(up, 0)])
            }
            InputCommand::MouseDoubleClick { x, y } => {
                let ok = unsafe { SetCursorPos(*x, *y) };
                if ok == 0 {
                    return Err(format!("SetCursorPos({x}, {y}) failed."));
                }
                send_inputs(&[
                    mouse_input(MOUSEEVENTF_LEFTDOWN, 0),
                    mouse_input(MOUSEEVENTF_LEFTUP, 0),
                    mouse_input(MOUSEEVENTF_LEFTDOWN, 0),
                    mouse_input(MOUSEEVENTF_LEFTUP, 0),
                ])
            }
            InputCommand::MouseDrag {
                from_x,
                from_y,
                to_x,
                to_y,
            } => {
                let ok = unsafe { SetCursorPos(*from_x, *from_y) };
                if ok == 0 {
                    return Err(format!("SetCursorPos({from_x}, {from_y}) failed."));
                }
                send_inputs(&[mouse_input(MOUSEEVENTF_LEFTDOWN, 0)])?;
                let steps = 8;
                for i in 1..=steps {
                    let nx = from_x + ((to_x - from_x) * i) / steps;
                    let ny = from_y + ((to_y - from_y) * i) / steps;
                    let _ = unsafe { SetCursorPos(nx, ny) };
                    std::thread::sleep(std::time::Duration::from_millis(12));
                }
                send_inputs(&[mouse_input(MOUSEEVENTF_LEFTUP, 0)])
            }
            InputCommand::MouseDown { x, y, button } => {
                let ok = unsafe { SetCursorPos(*x, *y) };
                if ok == 0 {
                    return Err(format!("SetCursorPos({x}, {y}) failed."));
                }
                let down = match button {
                    MouseButton::Left => MOUSEEVENTF_LEFTDOWN,
                    MouseButton::Right => MOUSEEVENTF_RIGHTDOWN,
                    MouseButton::Middle => MOUSEEVENTF_MIDDLEDOWN,
                };
                send_inputs(&[mouse_input(down, 0)])
            }
            InputCommand::MouseUp { button } => {
                let up = match button {
                    MouseButton::Left => MOUSEEVENTF_LEFTUP,
                    MouseButton::Right => MOUSEEVENTF_RIGHTUP,
                    MouseButton::Middle => MOUSEEVENTF_MIDDLEUP,
                };
                send_inputs(&[mouse_input(up, 0)])
            }
            InputCommand::KeyDown { key } => {
                let vk = map_key_name_to_vk(key)?;
                send_inputs(&[vk_input(vk, false)])
            }
            InputCommand::KeyUp { key } => {
                let vk = map_key_name_to_vk(key)?;
                send_inputs(&[vk_input(vk, true)])
            }
            InputCommand::MouseScroll { delta_y } => {
                // Clamp wheel notch delta to avoid extreme jumps.
                let clamped = (*delta_y).clamp(-1200, 1200);
                send_inputs(&[mouse_input(MOUSEEVENTF_WHEEL, clamped as u32)])
            }
            InputCommand::TypeText { text } => {
                // Separate KEYDOWN/KEYUP with conservative spacing (6ms hold, 12ms gap)
                // so Windows 11 RichEditD2DPT (Notepad) never coalesces KEYEVENTF_UNICODE
                // events even under CPU load. Check EmergencyStop + physical ESC between chars.
                for ch in text.encode_utf16() {
                    self.check_stop()?;
                    if ch == b'\r' as u16 {
                        continue;
                    }
                    if ch == b'\n' as u16 {
                        send_inputs(&[vk_input(0x0D, false)])?;
                        std::thread::sleep(std::time::Duration::from_millis(6));
                        send_inputs(&[vk_input(0x0D, true)])?;
                    } else {
                        send_inputs(&[unicode_input(ch, false)])?;
                        std::thread::sleep(std::time::Duration::from_millis(6));
                        send_inputs(&[unicode_input(ch, true)])?;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(12));
                }
                Ok(())
            }
            InputCommand::Hotkey { keys } => {
                if keys.is_empty() {
                    return Err("Hotkey list cannot be empty.".to_string());
                }
                let mut vks = Vec::with_capacity(keys.len());
                for key in keys {
                    vks.push(map_key_name_to_vk(key)?);
                }
                let mut events = Vec::with_capacity(vks.len() * 2);
                for &vk in &vks {
                    events.push(vk_input(vk, false));
                }
                for &vk in vks.iter().rev() {
                    events.push(vk_input(vk, true));
                }
                send_inputs(&events)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win32_input_struct_layout_matches_platform_abi() {
        #[cfg(target_pointer_width = "64")]
        assert_eq!(std::mem::size_of::<INPUT>(), 40);
        #[cfg(target_pointer_width = "32")]
        assert_eq!(std::mem::size_of::<INPUT>(), 28);
    }

    #[test]
    fn key_mapping_handles_common_chords_and_rejects_unknown() {
        assert_eq!(map_key_name_to_vk("ctrl").unwrap(), 0x11);
        assert_eq!(map_key_name_to_vk("c").unwrap(), b'C' as u16);
        assert_eq!(map_key_name_to_vk("Enter").unwrap(), 0x0D);
        assert_eq!(map_key_name_to_vk("F5").unwrap(), 0x74);
        assert!(map_key_name_to_vk("NonExistentKey").is_err());
    }

    #[test]
    fn media_key_allowlist_maps_four_exact_vks_and_rejects_unknown() {
        assert_eq!(map_media_control_to_vk("play_pause"), Some(0xB3));
        assert_eq!(map_media_control_to_vk("next"), Some(0xB0));
        assert_eq!(map_media_control_to_vk("previous"), Some(0xB1));
        assert_eq!(map_media_control_to_vk("mute"), Some(0xAD));
        assert_eq!(map_media_control_to_vk("delete_file"), None);
        assert_eq!(map_media_control_to_vk("alt+f4"), None);
    }

    #[test]
    fn primary_screen_size_is_positive() {
        let (w, h) = primary_screen_size();
        assert!(w >= 1 && h >= 1);
    }
}
