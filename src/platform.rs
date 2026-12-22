//! Window identity, geometry and native input shared by the shell and the workers.
use crate::display::Bounds;
use std::{mem, ptr};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::*,
    UI::{
        HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
        Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_SHIFT, VK_F1},
        WindowsAndMessaging::*,
    },
};

pub fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

pub fn game_window() -> Option<HWND> {
    let window = unsafe { FindWindowW(ptr::null(), wide("Path of Exile 2").as_ptr()) };
    (!window.is_null()).then_some(window)
}

pub fn window_pid(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    pid
}

/// A window handle can be recycled while a background task is running.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ClientWindow {
    handle: usize,
    pid: u32,
}

impl ClientWindow {
    pub fn find() -> Option<Self> {
        let window = game_window()?;
        let pid = window_pid(window);
        (pid != 0).then_some(Self {
            handle: window as usize,
            pid,
        })
    }

    pub fn handle(self) -> HWND {
        self.handle as HWND
    }

    pub fn pid(self) -> u32 {
        self.pid
    }

    pub fn current(self) -> bool {
        window_pid(self.handle()) == self.pid
    }

    pub fn focused(self) -> bool {
        active(self.handle()) && self.current()
    }

    /// A matching title alone must never authorize OCR after a failed game attach.
    pub fn known_executable(self) -> bool {
        use windows_sys::Win32::{
            Foundation::CloseHandle,
            System::Threading::{
                OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        };
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, self.pid) };
        if process.is_null() {
            return false;
        }
        let mut path = vec![0u16; 32768];
        let mut len = path.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len) };
        unsafe { CloseHandle(process) };
        ok != 0 && client_executable(&String::from_utf16_lossy(&path[..len as usize]))
    }

    #[cfg(test)]
    pub fn fixture(pid: u32) -> Self {
        Self { handle: 42, pid }
    }
}

fn client_executable(path: &str) -> bool {
    let name = path.rsplit(['\\', '/']).next().unwrap_or("");
    [
        "PathOfExile.exe",
        "PathOfExileSteam.exe",
        "PathOfExile_x64.exe",
        "PathOfExile_x64Steam.exe",
        "PathOfExileEGS.exe",
        "PathOfExile2.exe",
        "PathOfExile2Steam.exe",
        "PathOfExile2_x64.exe",
        "PathOfExile2_x64Steam.exe",
        "PathOfExile2EGS.exe",
    ]
    .iter()
    .any(|known| name.eq_ignore_ascii_case(known))
}

#[test]
fn window_only_capture_checks_the_exact_executable_name() {
    assert!(client_executable(r"C:\Games\PathOfExileSteam.exe"));
    assert!(client_executable("pathofexile.exe"));
    assert!(!client_executable(r"C:\PathOfExile.exe\viewer.exe"));
    assert!(!client_executable("PathOfExile.exe.bak"));
}

pub fn set_dpi_awareness() {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

pub fn game_bounds(game: HWND) -> Option<Bounds> {
    let mut rect: RECT = unsafe { mem::zeroed() };
    let mut origin = POINT { x: 0, y: 0 };
    let ok =
        unsafe { GetClientRect(game, &mut rect) != 0 && ClientToScreen(game, &mut origin) != 0 };
    (ok && rect.right > 0 && rect.bottom > 0).then_some(Bounds {
        x: origin.x,
        y: origin.y,
        width: rect.right,
        height: rect.bottom,
    })
}

pub fn active(game: HWND) -> bool {
    unsafe { GetForegroundWindow() == game && IsIconic(game) == 0 }
}

#[cfg(feature = "diagnostics")]
pub fn visible_game_bounds(game: HWND) -> Option<Bounds> {
    (unsafe { IsWindowVisible(game) != 0 && IsIconic(game) == 0 })
        .then(|| game_bounds(game))
        .flatten()
}

pub fn exists(game: HWND) -> bool {
    unsafe { IsWindow(game) != 0 }
}

pub fn settings_error(message: &str) {
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            wide(message).as_ptr(),
            wide("TrueSight Of Exile").as_ptr(),
            MB_OK | MB_ICONERROR,
        )
    };
}

pub(crate) fn radar_monitor(window: HWND) -> HMONITOR {
    unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) }
}

pub(crate) fn radar_frame_interval(monitor: HMONITOR) -> std::time::Duration {
    let mut info: MONITORINFOEXW = unsafe { mem::zeroed() };
    info.monitorInfo.cbSize = mem::size_of::<MONITORINFOEXW>() as u32;
    let mut mode: DEVMODEW = unsafe { mem::zeroed() };
    mode.dmSize = mem::size_of::<DEVMODEW>() as u16;
    let refresh = if !monitor.is_null()
        && unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) } != 0
        && unsafe { EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) }
            != 0
        && (30..=500).contains(&mode.dmDisplayFrequency)
    {
        mode.dmDisplayFrequency
    } else {
        60
    };
    // Keep an integer number of display refreshes per Radar frame, capped at 90 Hz.
    std::time::Duration::from_secs_f64(f64::from(refresh.div_ceil(90)) / f64::from(refresh))
}

pub fn settings_shortcut_allowed(value: &str) -> bool {
    parse_hotkey(value).is_some_and(|(mods, key)| {
        !(cfg!(feature = "diagnostics")
            && key == u32::from(VK_F1) + 8
            && (mods == 0 || mods == MOD_CONTROL | MOD_SHIFT))
    })
}
pub fn parse_hotkey(value: &str) -> Option<(u32, u32)> {
    let mut parts = value.split('+').peekable();
    let mut modifiers = 0;
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            let key = match part.as_bytes() {
                [key] if modifiers != 0 && (key.is_ascii_uppercase() || key.is_ascii_digit()) => {
                    u32::from(*key)
                }
                _ => {
                    let number: u32 = part.strip_prefix('F')?.parse().ok()?;
                    if !(1..=11).contains(&number) {
                        return None;
                    }
                    u32::from(VK_F1) + number - 1
                }
            };
            return ((modifiers, key) != (MOD_CONTROL | MOD_ALT, b'Q'.into()))
                .then_some((modifiers, key));
        }
        let flag = match part {
            "Ctrl" => MOD_CONTROL,
            "Alt" => MOD_ALT,
            "Shift" => MOD_SHIFT,
            _ => return None,
        };
        if modifiers & flag != 0 {
            return None;
        }
        modifiers |= flag;
    }
    None
}

pub fn cursor(bounds: Bounds) -> Option<crate::display::Screen> {
    let mut p = POINT { x: 0, y: 0 };
    (unsafe { GetCursorPos(&mut p) } != 0).then_some([p.x - bounds.x, p.y - bounds.y])
}
