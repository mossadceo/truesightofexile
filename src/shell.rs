//! The hidden command window outlives every render window. Its class, title,
//! mutex and WM_COMMAND protocol are also understood by older releases.
use crate::{
    platform::{parse_hotkey, settings_shortcut_allowed, wide},
    settings::{Language, Settings},
};
use std::{
    io, mem,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT,
        WPARAM,
    },
    System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
        },
        Shell::{
            NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
        },
        WindowsAndMessaging::*,
    },
};

#[cfg(any(test, feature = "diagnostics"))]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_SHIFT, VK_F1};

pub struct Instance(HANDLE);

impl Instance {
    pub fn start(profile: &Path) -> io::Result<Option<Self>> {
        Self::start_named(
            profile,
            "Local\\TruuesightRadar",
            crate::branding::RADAR_WINDOW_CLASS,
        )
    }

    fn start_named(profile: &Path, mutex: &str, class: &str) -> io::Result<Option<Self>> {
        let handle = unsafe { CreateMutexW(ptr::null(), 0, wide(mutex).as_ptr()) };
        let already_running = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let instance = Self(handle);
        if already_running {
            let lang = Settings::profile_source(profile)
                .ok()
                .and_then(|source| Settings::from_source(profile, source.as_deref()).ok())
                .map_or(Language::Ru, |settings| settings.language);
            let name = wide(class);
            for _ in 0..20 {
                let radar = unsafe { FindWindowW(name.as_ptr(), ptr::null()) };
                if !radar.is_null() {
                    let mut title = vec![0; unsafe { GetWindowTextLengthW(radar) } as usize + 1];
                    let length =
                        unsafe { GetWindowTextW(radar, title.as_mut_ptr(), title.len() as i32) };
                    if length > 0 {
                        let active =
                            PathBuf::from(std::ffi::OsString::from_wide(&title[..length as usize]));
                        let same = active == profile
                            || active.canonicalize().ok().is_some_and(|active| {
                                profile
                                    .canonicalize()
                                    .is_ok_and(|requested| active == requested)
                            });
                        if !same {
                            return Err(io::Error::new(
                                io::ErrorKind::AlreadyExists,
                                format!(
                                    "{} {}. {} {}.",
                                    lang.text("Уже открыт профиль", "Current profile:"),
                                    active.display(),
                                    lang.text(
                                        "Закройте TrueSight Of Exile, чтобы открыть",
                                        "Exit TrueSight Of Exile to open"
                                    ),
                                    profile.display(),
                                ),
                            ));
                        }
                        unsafe {
                            let mut pid = 0;
                            GetWindowThreadProcessId(radar, &mut pid);
                            AllowSetForegroundWindow(pid);
                            if PostMessageW(radar, WM_COMMAND, SETTINGS, 0) == 0 {
                                return Err(io::Error::last_os_error());
                            }
                        }
                        return Ok(None);
                    }
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                lang.text(
                    "TrueSight Of Exile уже запущен. Дождитесь открытия окна настроек.",
                    "TrueSight Of Exile is already running. Wait for the settings window to open.",
                ),
            ));
        }
        Ok(Some(instance))
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

pub struct Shell {
    window: HWND,
    input_active: bool,
    requested_hotkey: Option<(u32, u32)>,
    last_working_hotkey: Option<(u32, u32)>,
    registered_hotkey: Option<i32>,
    held_settings_key: Option<u32>,
    #[cfg(feature = "diagnostics")]
    report_hotkey_requested: bool,
}

const TRAY_MESSAGE: u32 = WM_APP + 1;
pub(crate) const SETTINGS: usize = 4;
const RELOAD: usize = 5;
const SETTINGS_ALTERNATE: usize = 6;
const TOGGLE_RADAR: usize = 7;
#[cfg(feature = "diagnostics")]
const BUG_REPORT: usize = 8;
#[cfg(feature = "diagnostics")]
const RUN_MARK: usize = 9;
const TRAY_ENGLISH: isize = 1;
const TRAY_RADAR_PAUSED: isize = 2;

#[derive(Default)]
pub struct Actions {
    pub settings: bool,
    pub toggle_settings: bool,
    pub reload: bool,
    pub toggle_radar: bool,
    #[cfg(feature = "diagnostics")]
    pub bug_report: bool,
    #[cfg(feature = "diagnostics")]
    pub run_mark: bool,
}

impl Shell {
    pub fn set_tray_presentation(&self, language: Language, radar_paused: bool) {
        let flags = (isize::from(language == Language::En) * TRAY_ENGLISH)
            | (isize::from(radar_paused) * TRAY_RADAR_PAUSED);
        unsafe {
            SetWindowLongPtrW(self.window, GWLP_USERDATA, flags);
        }
    }

    pub fn new(profile: &Path) -> io::Result<Self> {
        Self::create(profile, crate::branding::RADAR_WINDOW_CLASS, true)
    }

    fn create(profile: &Path, class: &str, tray: bool) -> io::Result<Self> {
        let name = wide(class);
        let title: Vec<_> = profile.as_os_str().encode_wide().chain([0]).collect();
        unsafe {
            let instance = GetModuleHandleW(ptr::null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: name.as_ptr(),
                ..mem::zeroed()
            };
            if RegisterClassW(&class) == 0 {
                return Err(io::Error::last_os_error());
            }
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                name.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            );
            if window.is_null() {
                return Err(io::Error::last_os_error());
            }
            let icon = NOTIFYICONDATAW {
                cbSize: mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: window,
                uID: 1,
                uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
                uCallbackMessage: TRAY_MESSAGE,
                hIcon: crate::branding::app_icon(true),
                szTip: {
                    let mut tip = [0; 128];
                    let label = wide("TrueSight Of Exile");
                    tip[..label.len()].copy_from_slice(&label);
                    tip
                },
                ..mem::zeroed()
            };
            if tray && Shell_NotifyIconW(NIM_ADD, &icon) == 0 {
                #[cfg(feature = "diagnostics")]
                eprintln!("Could not add notification-area icon.");
            }
            Ok(Self {
                window,
                input_active: false,
                requested_hotkey: None,
                last_working_hotkey: None,
                registered_hotkey: None,
                held_settings_key: None,
                #[cfg(feature = "diagnostics")]
                report_hotkey_requested: false,
            })
        }
    }

    #[cfg(feature = "diagnostics")]
    pub fn set_report_hotkey(&mut self, active: bool) {
        if active == self.report_hotkey_requested {
            return;
        }
        self.report_hotkey_requested = active;
        unsafe {
            if active {
                if RegisterHotKey(
                    self.window,
                    BUG_REPORT as i32,
                    MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
                    u32::from(VK_F1) + 8,
                ) == 0
                {
                    crate::bug_reports::event(
                        "hotkey_error",
                        serde_json::json!("Ctrl+Shift+F9 unavailable"),
                    );
                }
                if RegisterHotKey(
                    self.window,
                    RUN_MARK as i32,
                    MOD_NOREPEAT,
                    u32::from(VK_F1) + 8,
                ) == 0
                {
                    eprintln!("F9 run marker unavailable");
                    crate::bug_reports::event("hotkey_error", serde_json::json!("F9 unavailable"));
                }
            } else {
                UnregisterHotKey(self.window, BUG_REPORT as i32);
                UnregisterHotKey(self.window, RUN_MARK as i32);
            }
        }
    }

    pub fn set_input_active(&mut self, active: bool, hotkey: &str) -> Option<bool> {
        let requested = if active { parse_hotkey(hotkey) } else { None };
        let binding = requested.filter(|_| settings_shortcut_allowed(hotkey));
        unsafe {
            if active != self.input_active {
                if active {
                    RegisterHotKey(
                        self.window,
                        2,
                        MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                        b'Q'.into(),
                    );
                } else {
                    UnregisterHotKey(self.window, 2);
                }
                self.input_active = active;
            }
            if binding != self.requested_hotkey {
                self.requested_hotkey = binding;
                if let Some((modifiers, key)) = binding {
                    if self.registered_hotkey.is_none() || self.last_working_hotkey != binding {
                        let next = if self.registered_hotkey == Some(SETTINGS as i32) {
                            SETTINGS_ALTERNATE as i32
                        } else {
                            SETTINGS as i32
                        };
                        if RegisterHotKey(self.window, next, modifiers | MOD_NOREPEAT, key) != 0 {
                            if let Some(previous) = self.registered_hotkey.replace(next) {
                                UnregisterHotKey(self.window, previous);
                            }
                            self.last_working_hotkey = binding;
                        } else if self.registered_hotkey.is_none()
                            && let Some((modifiers, key)) = self.last_working_hotkey
                            && RegisterHotKey(self.window, next, modifiers | MOD_NOREPEAT, key) != 0
                        {
                            self.registered_hotkey = Some(next);
                        }
                    }
                } else if let Some(previous) = self.registered_hotkey.take() {
                    UnregisterHotKey(self.window, previous);
                }
            }
        }
        requested.map(|requested| {
            self.registered_hotkey.is_some() && self.last_working_hotkey == Some(requested)
        })
    }

    fn accept_settings_press(&mut self, id: usize) -> bool {
        if self.registered_hotkey != Some(id as i32) || self.held_settings_key.is_some() {
            return false;
        }
        self.held_settings_key = self.last_working_hotkey.map(|(_, key)| key);
        self.held_settings_key.is_some()
    }

    pub fn pump(&mut self) -> Option<Actions> {
        let mut message: MSG = unsafe { mem::zeroed() };
        let mut actions = Actions::default();
        unsafe {
            while PeekMessageW(&mut message, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                match (message.message, message.wParam) {
                    (WM_QUIT, _) | (WM_HOTKEY | WM_COMMAND, 2) => return None,
                    (WM_HOTKEY, id @ (SETTINGS | SETTINGS_ALTERNATE)) => {
                        actions.toggle_settings |= self.accept_settings_press(id);
                    }
                    (WM_COMMAND, SETTINGS) => actions.settings = true,
                    (WM_COMMAND, RELOAD) => actions.reload = true,
                    (WM_COMMAND, TOGGLE_RADAR) => actions.toggle_radar = !actions.toggle_radar,
                    #[cfg(feature = "diagnostics")]
                    (WM_COMMAND | WM_HOTKEY, BUG_REPORT) => actions.bug_report = true,
                    #[cfg(feature = "diagnostics")]
                    (WM_HOTKEY, RUN_MARK) => actions.run_mark = true,
                    _ => {
                        TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                }
            }
        }
        // Keep the press latched across any re-registration during a focus transfer.
        if self
            .held_settings_key
            .is_some_and(|key| unsafe { GetAsyncKeyState(key as i32) } >= 0)
        {
            self.held_settings_key = None;
        }
        Some(actions)
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        let _ = self.set_input_active(false, "");
        #[cfg(feature = "diagnostics")]
        self.set_report_hotkey(false);
        unsafe {
            let icon = NOTIFYICONDATAW {
                cbSize: mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.window,
                uID: 1,
                ..mem::zeroed()
            };
            Shell_NotifyIconW(NIM_DELETE, &icon);
            DestroyWindow(self.window);
        }
    }
}

unsafe extern "system" fn window_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        TRAY_MESSAGE => {
            match l as u32 {
                WM_LBUTTONUP => unsafe {
                    PostMessageW(window, WM_COMMAND, SETTINGS, 0);
                },
                WM_RBUTTONUP => unsafe {
                    let flags = GetWindowLongPtrW(window, GWLP_USERDATA);
                    let lang = if flags & TRAY_ENGLISH != 0 {
                        Language::En
                    } else {
                        Language::Ru
                    };
                    let toggle_radar = if flags & TRAY_RADAR_PAUSED != 0 {
                        lang.text("Возобновить показ радара", "Resume radar")
                    } else {
                        lang.text("Временно скрыть радар", "Temporarily hide radar")
                    };
                    let menu = CreatePopupMenu();
                    if !menu.is_null() {
                        for (command, label) in [
                            (SETTINGS, lang.text("Настройки", "Settings")),
                            (TOGGLE_RADAR, toggle_radar),
                            (RELOAD, lang.text("Перечитать настройки", "Reload settings")),
                            (2, lang.text("Выход", "Exit")),
                        ] {
                            AppendMenuW(menu, MF_STRING, command, wide(label).as_ptr());
                        }
                        #[cfg(feature = "diagnostics")]
                        AppendMenuW(
                            menu,
                            MF_STRING,
                            BUG_REPORT,
                            wide(lang.text(
                                "Сообщить о проблеме\tCtrl+Shift+F9",
                                "Report a problem\tCtrl+Shift+F9",
                            ))
                            .as_ptr(),
                        );
                        let mut point = POINT { x: 0, y: 0 };
                        GetCursorPos(&mut point);
                        SetForegroundWindow(window);
                        let command = TrackPopupMenu(
                            menu,
                            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                            point.x,
                            point.y,
                            0,
                            window,
                            ptr::null(),
                        );
                        DestroyMenu(menu);
                        if command != 0 {
                            PostMessageW(window, WM_COMMAND, command as usize, 0);
                        }
                        PostMessageW(window, WM_NULL, 0, 0);
                    }
                },
                _ => {}
            }
            0
        }
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(window, msg, w, l) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn message_window() -> Shell {
        let window = unsafe {
            CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                ptr::null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        assert!(!window.is_null());
        Shell {
            window,
            input_active: true,
            requested_hotkey: None,
            last_working_hotkey: None,
            registered_hotkey: None,
            held_settings_key: None,
            #[cfg(feature = "diagnostics")]
            report_hotkey_requested: false,
        }
    }

    #[test]
    fn tray_pause_preserves_language_and_settings_commands() {
        let mut shell = message_window();
        shell.registered_hotkey = Some(SETTINGS_ALTERNATE as i32);
        shell.last_working_hotkey = parse_hotkey("F10");
        for (language, paused, flags) in [
            (Language::Ru, false, 0),
            (Language::Ru, true, TRAY_RADAR_PAUSED),
            (Language::En, true, TRAY_ENGLISH | TRAY_RADAR_PAUSED),
            (Language::En, false, TRAY_ENGLISH),
        ] {
            shell.set_tray_presentation(language, paused);
            assert_eq!(
                unsafe { GetWindowLongPtrW(shell.window, GWLP_USERDATA) },
                flags
            );
        }
        unsafe {
            assert_ne!(PostMessageW(shell.window, WM_COMMAND, TOGGLE_RADAR, 0), 0);
            assert_ne!(PostMessageW(shell.window, WM_COMMAND, SETTINGS, 0), 0);
            assert_ne!(
                PostMessageW(shell.window, WM_HOTKEY, SETTINGS_ALTERNATE, 0),
                0
            );
        }
        let actions = shell.pump().unwrap();
        assert!(actions.toggle_radar);
        assert!(actions.settings);
        assert!(actions.toggle_settings);
    }

    #[test]
    fn held_key_cannot_toggle_again_during_reregistration() {
        let mut shell = message_window();
        shell.last_working_hotkey = parse_hotkey("F10");
        shell.registered_hotkey = Some(SETTINGS as i32);
        assert!(shell.accept_settings_press(SETTINGS));
        shell.registered_hotkey = Some(SETTINGS_ALTERNATE as i32);
        assert!(!shell.accept_settings_press(SETTINGS_ALTERNATE));
        shell.held_settings_key = None;
        assert!(!shell.accept_settings_press(SETTINGS));
        assert!(shell.accept_settings_press(SETTINGS_ALTERNATE));
    }

    #[test]
    fn occupied_hotkey_keeps_the_previous_binding() {
        let mut shell = message_window();
        let keys = (1..=11).map(|key| format!("Ctrl+Alt+Shift+F{key}"));
        let previous = keys
            .clone()
            .find(|key| shell.set_input_active(true, key) == Some(true))
            .expect("a test hotkey is available");
        let previous_id = shell.registered_hotkey;
        let occupied = keys
            .filter(|key| key != &previous)
            .find(|key| {
                let (modifiers, key) = parse_hotkey(key).unwrap();
                unsafe { RegisterHotKey(ptr::null_mut(), 42, modifiers, key) != 0 }
            })
            .expect("a second test hotkey is available");
        let installed = shell.set_input_active(true, &occupied);
        unsafe { UnregisterHotKey(ptr::null_mut(), 42) };
        assert_eq!(installed, Some(false));
        assert_eq!(shell.registered_hotkey, previous_id);
        assert_eq!(shell.last_working_hotkey, parse_hotkey(&previous));
    }

    #[test]
    fn settings_hotkey_accepts_function_keys_and_safe_combinations() {
        for key in ["F9", "Ctrl+Shift+F9", "Shift+Ctrl+F9"] {
            assert_eq!(
                settings_shortcut_allowed(key),
                !cfg!(feature = "diagnostics")
            );
        }
        assert_eq!(parse_hotkey("F10"), Some((0, u32::from(VK_F1) + 9)));
        assert_eq!(
            parse_hotkey("Ctrl+Shift+K"),
            Some((MOD_CONTROL | MOD_SHIFT, b'K'.into()))
        );
        assert!(parse_hotkey("F12").is_none());
        assert!(parse_hotkey("A").is_none());
        assert!(parse_hotkey("Ctrl+Alt+Q").is_none());
    }

    #[test]
    fn command_window_survives_render_window_destruction_and_reactivation() {
        use crate::{
            display::{Bounds, Frame},
            overlay::Overlay,
        };
        let profile = std::env::temp_dir().join(format!("tsoe-shell-{}.json", std::process::id()));
        let class = format!("TrueSight Shell Test {}", std::process::id());
        let mutex = format!("Local\\{class}");
        let start = |profile: &Path| Instance::start_named(profile, &mutex, &class);
        let _instance = start(&profile).unwrap().unwrap();
        let mut shell = Shell::create(&profile, &class, false).unwrap();
        let mut layer = Overlay::new();
        let bounds = Bounds {
            x: -12000,
            y: -12000,
            width: 96,
            height: 48,
        };
        let frame = Frame::default();
        layer.draw_marks(bounds, &frame).unwrap();
        let old = layer.test_handle();
        assert_ne!(old, shell.window);
        assert!(unsafe { IsWindowVisible(shell.window) == 0 });
        assert_ne!(unsafe { DestroyWindow(old) }, 0);
        assert!(layer.lost());
        assert!(start(&profile).unwrap().is_none());
        assert!(shell.pump().unwrap().settings);
        assert!(
            matches!(start(&profile.with_extension("other.json")), Err(error) if error.kind()==io::ErrorKind::AlreadyExists)
        );
        layer.discard_surfaces();
        layer.draw_marks(bounds, &frame).unwrap();
        assert!(!layer.lost());
        assert_ne!(unsafe { IsWindowVisible(layer.test_handle()) }, 0);
        unsafe {
            PostMessageW(shell.window, TRAY_MESSAGE, 0, WM_LBUTTONUP as isize);
            PostMessageW(shell.window, WM_COMMAND, TOGGLE_RADAR, 0);
            PostMessageW(shell.window, WM_COMMAND, RELOAD, 0);
        }
        let actions = shell.pump().unwrap();
        assert!(actions.settings && actions.toggle_radar && actions.reload);
        assert_ne!(unsafe { PostMessageW(shell.window, WM_COMMAND, 2, 0) }, 0);
        assert!(shell.pump().is_none());
    }
}
