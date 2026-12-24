//! Explorer owns the notification area and can replace it while the
//! application, command window and hotkeys keep running.
use super::*;
use std::{sync::OnceLock, time::Instant};
use windows_sys::Win32::{
    Foundation::POINT,
    UI::Shell::{
        NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
        Shell_NotifyIconW,
    },
};

pub(super) const RESTORE: u32 = WM_APP + 2;
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();
const RETRY: Duration = Duration::from_secs(2);

pub(super) fn taskbar_created(msg: u32) -> bool {
    msg != 0 && TASKBAR_CREATED.get() == Some(&msg)
}

pub(super) enum Tray {
    Disabled,
    Pending(Instant),
    Visible,
}

impl Tray {
    pub fn new(enabled: bool) -> Self {
        if enabled {
            TASKBAR_CREATED
                .get_or_init(|| unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) });
            Self::Pending(Instant::now())
        } else {
            Self::Disabled
        }
    }

    pub fn lost(&mut self) {
        if !matches!(self, Self::Disabled) {
            *self = Self::Pending(Instant::now());
        }
    }

    pub fn ensure(&mut self, now: Instant, add: impl FnOnce() -> bool) {
        if matches!(self, Self::Pending(deadline) if now >= *deadline) {
            *self = if add() {
                Self::Visible
            } else {
                Self::Pending(now + RETRY)
            };
        }
    }

    pub fn remove(&self, window: HWND) {
        if matches!(self, Self::Disabled) {
            return;
        }
        unsafe {
            let icon = NOTIFYICONDATAW {
                cbSize: mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: window,
                uID: 1,
                ..mem::zeroed()
            };
            Shell_NotifyIconW(NIM_DELETE, &icon);
        }
    }
}

pub(super) fn install(window: HWND) -> bool {
    unsafe {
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
        Shell_NotifyIconW(NIM_ADD, &icon) != 0 || Shell_NotifyIconW(NIM_MODIFY, &icon) != 0
    }
}

pub(super) fn click(window: HWND, message: u32) {
    match message {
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
}

#[test]
fn taskbar_recreation_retries_without_adding_duplicate_icons() {
    let mut tray = Tray::new(true);
    let taskbar = *TASKBAR_CREATED.get().unwrap();
    assert!(taskbar_created(taskbar));
    assert!(!taskbar_created(WM_NULL));
    let now = Instant::now();
    tray.ensure(now, || false);
    tray.ensure(now + RETRY / 2, || unreachable!());
    tray.ensure(now + RETRY, || true);
    assert!(matches!(tray, Tray::Visible));
    tray.ensure(now + 3 * RETRY, || unreachable!());
    tray.lost();
    tray.ensure(Instant::now(), || true);
    assert!(matches!(tray, Tray::Visible));
    let mut disabled = Tray::Disabled;
    disabled.lost();
    disabled.ensure(Instant::now(), || unreachable!());
}
