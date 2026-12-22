use std::{io, mem, os::windows::ffi::OsStrExt, path::Path, ptr};
use windows_sys::Win32::{
    Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey,
            UnregisterHotKey, VK_F1,
        },
        Shell::{
            NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
        },
        WindowsAndMessaging::*,
    },
};

use crate::{
    atlas::{Atlas, blend},
    game::{Kind, Point, Position},
    map_ui::View,
    memory::wide,
    settings::{Language, Settings},
};

const TRANSPARENT_PIXEL: u32 = rgb(1, 0, 1);
const CONTOUR_CORE: u32 = rgb(147, 169, 184);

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

mod atlas_surface;
mod contour_layer;

const fn rgb(red: u8, green: u8, blue: u8) -> u32 {
    red as u32 | (green as u32) << 8 | (blue as u32) << 16
}

pub struct Overlay {
    window: HWND,
    surface: Option<Surface>,
    contour_layer: Option<contour_layer::ContourLayer>,
    split_enabled: bool,
    #[cfg(feature = "diagnostics")]
    dynamic_bounds: Option<(Bounds, [i32; 2])>,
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Default)]
pub enum Presented {
    #[default]
    Hidden,
    Radar(Bounds, Position, View, Option<usize>),
    Atlas(Bounds, crate::atlas_revealer::Frame),
    Prices,
}

impl Presented {
    pub fn hide(&mut self, overlay: &Overlay, scene: &mut crate::atlas_revealer::Scene) {
        self.clear(scene);
        overlay.hide();
    }

    fn clear(&mut self, scene: &mut crate::atlas_revealer::Scene) {
        scene.invalidate_picture();
        *self = Self::Hidden;
    }

    pub fn prices(&mut self, changed: bool) -> bool {
        let redraw = changed || !matches!(self, Self::Prices);
        *self = Self::Prices;
        redraw
    }

    pub fn atlas(
        &mut self,
        bounds: Bounds,
        update: crate::atlas_revealer::FrameUpdate,
    ) -> Option<&crate::atlas_revealer::Frame> {
        let crate::atlas_revealer::FrameUpdate::Draw(next) = update else {
            return None;
        };
        if matches!(self, Self::Atlas(old, frame) if *old == bounds && *frame == next) {
            return None;
        }
        *self = Self::Atlas(bounds, next);
        match self {
            Self::Atlas(_, frame) => Some(frame),
            _ => unreachable!(),
        }
    }

    pub fn invalidate_radar(&mut self) {
        if matches!(self, Self::Radar(..)) {
            *self = Self::Hidden;
        }
    }

    pub fn radar(&mut self, bounds: Bounds, frame: &Frame<'_>, changed: bool) -> bool {
        if !changed
            && matches!(self, Self::Radar(b,p,v,s) if (*b,*p,*v,*s) == (bounds,frame.player,frame.view,frame.selected))
        {
            return false;
        }
        *self = Self::Radar(bounds, frame.player, frame.view, frame.selected);
        true
    }

    #[cfg(feature = "diagnostics")]
    pub fn atlas_frame(&self) -> Option<&crate::atlas_revealer::Frame> {
        if let Self::Atlas(_, frame) = self {
            Some(frame)
        } else {
            None
        }
    }

    pub fn radar_view(&self) -> Option<View> {
        if let Self::Radar(_, _, view, _) = self {
            Some(*view)
        } else {
            None
        }
    }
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

impl Overlay {
    pub fn set_tray_presentation(&self, language: Language, radar_paused: bool) {
        let flags = isize::from(language == Language::En) * TRAY_ENGLISH
            | isize::from(radar_paused) * TRAY_RADAR_PAUSED;
        unsafe {
            SetWindowLongPtrW(self.window, GWLP_USERDATA, flags);
        }
    }

    pub fn new(profile: &Path) -> io::Result<Self> {
        let name = wide(crate::branding::RADAR_WINDOW_CLASS);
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
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST,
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
            if Shell_NotifyIconW(NIM_ADD, &icon) == 0 {
                #[cfg(feature = "diagnostics")]
                eprintln!("Could not add notification-area icon.");
            }
            Ok(Self {
                window,
                surface: None,
                contour_layer: None,
                split_enabled: std::env::var_os("TSOE_LEGACY_RADAR").is_none(),
                #[cfg(feature = "diagnostics")]
                dynamic_bounds: None,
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

    pub fn hide(&self) {
        self.hide_contour();
        unsafe { ShowWindow(self.window, SW_HIDE) };
    }

    fn hide_contour(&self) {
        if let Some(layer) = &self.contour_layer {
            layer.hide();
        }
    }

    #[cfg(feature = "diagnostics")]
    pub fn report_window(&self, game: HWND, bounds: Bounds) -> ReportWindow {
        let overlay = self.surface.as_ref().and_then(|surface| {
            let mut rect: RECT = unsafe { mem::zeroed() };
            if unsafe {
                IsWindowVisible(self.window) == 0 || GetWindowRect(self.window, &mut rect) == 0
            } {
                return None;
            }
            let actual = Bounds {
                x: rect.left,
                y: rect.top,
                width: rect.right - rect.left,
                height: rect.bottom - rect.top,
            };
            let (expected, [source_x, source_y]) = self.dynamic_bounds.unwrap_or((
                Bounds {
                    width: surface.size.0,
                    height: surface.size.1,
                    ..actual
                },
                [0, 0],
            ));
            if actual != expected
                || actual.x < bounds.x
                || actual.y < bounds.y
                || rect.right > bounds.x + bounds.width
                || rect.bottom > bounds.y + bounds.height
            {
                return None;
            }
            let (width, height) = report_size(bounds);
            let contour = self.contour_layer.as_ref().filter(|layer| layer.visible());
            let mut scaled = Vec::with_capacity(width as usize * height as usize);
            for y in 0..height {
                let sy = bounds.y + y * bounds.height / height;
                for x in 0..width {
                    let sx = bounds.x + x * bounds.width / width;
                    let mut above = if (actual.x..rect.right).contains(&sx)
                        && (actual.y..rect.bottom).contains(&sy)
                    {
                        surface.pixel(sx - actual.x + source_x, sy - actual.y + source_y)
                    } else {
                        [0; 4]
                    };
                    if let Some(contour) = contour {
                        let alpha = u16::from(above[3]);
                        for (out, terrain) in above.iter_mut().zip(contour.pixel(sx, sy)) {
                            *out = out.saturating_add(
                                ((u16::from(terrain) * (255 - alpha) + 127) / 255) as u8,
                            );
                        }
                    }
                    scaled.push(above);
                }
            }
            Some(scaled)
        });
        ReportWindow {
            hwnd: game as usize,
            pid: crate::memory::window_pid(game),
            bounds,
            overlay,
        }
    }

    pub fn draw(
        &mut self,
        bounds: Bounds,
        frame: Frame<'_>,
        contour: &std::sync::Arc<[[Position; 2]]>,
    ) -> io::Result<()> {
        if self.split_enabled && frame.view.large && frame.settings.contour && !contour.is_empty() {
            match self.draw_split(bounds, &frame, contour) {
                Ok(()) => return Ok(()),
                Err(_) => {
                    self.contour_layer = None;
                    self.split_enabled = false;
                }
            }
        }
        self.hide_contour();
        self.draw_combined(bounds, frame)
    }

    fn draw_combined(&mut self, mut bounds: Bounds, frame: Frame<'_>) -> io::Result<()> {
        let mut origin = [0, 0];
        // UpdateLayeredWindow copies the entire bitmap, including transparent pixels.
        let settings = frame.settings;
        if !frame.view.large
            || (settings.poi_in_clip && (!settings.contour || settings.contour_in_clip))
        {
            let [l, t, r, b] = frame.view.clip;
            let (x, y) = (l.max(0), t.max(0));
            let (w, h) = (r.min(bounds.width) - x, b.min(bounds.height) - y);
            if w <= 0 || h <= 0 {
                self.hide();
                return Ok(());
            }
            bounds = Bounds {
                x: bounds.x + x,
                y: bounds.y + y,
                width: w,
                height: h,
            };
            origin = [x, y];
        }
        self.present(bounds, false, frame.view.large, |surface| {
            surface.draw(frame, origin, false);
            Ok(())
        })
    }

    pub fn draw_atlas(
        &mut self,
        bounds: Bounds,
        frame: &crate::atlas_revealer::Frame,
    ) -> io::Result<()> {
        self.hide_contour();
        self.present(bounds, true, false, |surface| surface.draw_atlas(frame))
    }

    fn present(
        &mut self,
        bounds: Bounds,
        _atlas: bool,
        partial_updates: bool,
        draw: impl FnOnce(&mut Surface) -> io::Result<()>,
    ) -> io::Result<()> {
        #[cfg(feature = "diagnostics")]
        {
            self.dynamic_bounds = None;
        }
        if self
            .surface
            .as_ref()
            .is_none_or(|surface| surface.size != (bounds.width, bounds.height))
        {
            self.surface = Some(Surface::new(bounds.width, bounds.height)?);
        }
        let surface = self.surface.as_mut().unwrap();
        draw(surface)?;
        let content = partial_updates.then(|| surface.content_rect());
        let position = POINT {
            x: bounds.x,
            y: bounds.y,
        };
        let size = SIZE {
            cx: bounds.width,
            cy: bounds.height,
        };
        let origin = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        #[cfg(feature = "diagnostics")]
        let _perf = _atlas.then(|| crate::atlas_revealer::perf::scope("present"));
        unsafe {
            let visible = IsWindowVisible(self.window) != 0;
            // Include the previous content so moving shapes leave no stale pixels.
            let partial = visible
                && surface
                    .presented_content
                    .zip(content)
                    .is_some_and(|(previous, current)| {
                        let dirty = union_rect(previous, current);
                        UpdateLayeredWindowIndirect(
                            self.window,
                            &UPDATELAYEREDWINDOWINFO {
                                cbSize: mem::size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
                                hdcDst: ptr::null_mut(),
                                pptDst: &position,
                                psize: &size,
                                hdcSrc: surface.dc,
                                pptSrc: &origin,
                                crKey: 0,
                                pblend: &blend,
                                dwFlags: ULW_ALPHA | ULW_EX_NORESIZE,
                                prcDirty: &dirty,
                            },
                        ) != 0
                    });
            if !partial
                && UpdateLayeredWindow(
                    self.window,
                    ptr::null_mut(),
                    &position,
                    &size,
                    surface.dc,
                    &origin,
                    0,
                    &blend,
                    ULW_ALPHA,
                ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            surface.presented_content = content;
            if !visible {
                ShowWindow(self.window, SW_SHOWNOACTIVATE);
            }
        }
        Ok(())
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        let _ = self.set_input_active(false, "");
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

#[cfg(feature = "diagnostics")]
pub struct ReportWindow {
    hwnd: usize,
    pid: u32,
    bounds: Bounds,
    overlay: Option<Vec<[u8; 4]>>,
}

#[cfg(feature = "diagnostics")]
fn report_size(bounds: Bounds) -> (i32, i32) {
    let scale = (1366.0 / f64::from(bounds.width))
        .min(768.0 / f64::from(bounds.height))
        .min(1.0);
    let width = ((f64::from(bounds.width) * scale).round() as i32).max(1);
    let height = ((f64::from(bounds.height) * scale).round() as i32).max(1);
    (width, height)
}

#[cfg(feature = "diagnostics")]
impl ReportWindow {
    pub fn screenshot(self) -> io::Result<(u32, u32, Vec<u8>)> {
        let window = self.hwnd as HWND;
        let bounds = self.bounds;
        let is_same_client = || {
            crate::memory::window_pid(window) == self.pid
                && visible_game_bounds(window).is_some_and(|current| {
                    (current.width, current.height) == (bounds.width, bounds.height)
                })
        };
        if self.pid == 0 || !is_same_client() {
            return Err(io::Error::other(
                "game window closed or resized before capture",
            ));
        }
        if i64::from(bounds.width) * i64::from(bounds.height) > 33_554_432 {
            return Err(io::Error::other("game window is too large to capture"));
        }
        let client = Surface::new(bounds.width, bounds.height)?;
        let (width, height) = report_size(bounds);
        let surface = Surface::new(width, height)?;
        unsafe {
            if !client.capture_client(window) || !is_same_client() {
                return Err(io::Error::other("game client capture unavailable"));
            }
            SetStretchBltMode(surface.dc, HALFTONE);
            if StretchBlt(
                surface.dc,
                0,
                0,
                width,
                height,
                client.dc,
                0,
                0,
                bounds.width,
                bounds.height,
                SRCCOPY,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            GdiFlush();
        }
        let bgra = unsafe {
            std::slice::from_raw_parts(
                surface.pixels.cast::<[u8; 4]>(),
                width as usize * height as usize,
            )
        };
        if bgra.iter().all(|pixel| pixel[..3] == [0; 3]) {
            return Err(io::Error::other(
                "game client capture returned a blank image",
            ));
        }
        let mut pixels = Vec::with_capacity(bgra.len() * 3);
        for (index, &[b, g, r, _]) in bgra.iter().enumerate() {
            let [ob, og, or, alpha] = self
                .overlay
                .as_ref()
                .map_or([0; 4], |overlay| overlay[index]);
            let over = |base: u8, top: u8| {
                top.saturating_add(((u16::from(base) * u16::from(255 - alpha) + 127) / 255) as u8)
            };
            pixels.extend_from_slice(&[over(r, or), over(g, og), over(b, ob)]);
        }
        Ok((width as u32, height as u32, pixels))
    }
}

#[derive(Clone, Copy)]
pub struct Frame<'a> {
    pub player: Position,
    pub view: View,
    pub contour: &'a [[Position; 2]],
    pub points: &'a [Point],
    pub routes: &'a [Route],
    pub selected: Option<usize>,
    pub atlas: Option<&'a Atlas>,
    pub settings: &'a Settings,
    pub reached_sockets: &'a std::collections::HashSet<usize>,
    pub reached: &'a std::collections::HashSet<usize>,
}

#[derive(Clone, PartialEq)]
pub struct Route {
    pub id: usize,
    pub path: Vec<Position>,
    pub color: [u8; 3],
}

#[derive(Default)]
pub(crate) struct Capture(Option<Surface>);

impl Capture {
    pub fn read(&mut self, window: HWND, bounds: Bounds) -> Option<&[[u8; 4]]> {
        let (w, h) = (bounds.width, bounds.height);
        if i64::from(w) * i64::from(h) > 33_554_432 || game_bounds(window) != Some(bounds) {
            return None;
        }
        if self.0.as_ref().is_none_or(|s| s.size != (w, h)) {
            self.0 = Some(Surface::new(w, h).ok()?);
        }
        let surface = self.0.as_ref()?;
        if !surface.capture_client(window) || game_bounds(window) != Some(bounds) {
            return None;
        }
        unsafe {
            Some(std::slice::from_raw_parts(
                surface.pixels.cast(),
                (w * h) as usize,
            ))
        }
    }
}

impl Surface {
    // Ask the game to render its client directly. Screen copies can include
    // the radar's own route lines or miss the DirectX swap chain entirely.
    fn capture_client(&self, window: HWND) -> bool {
        use windows_sys::Win32::Storage::Xps::{PW_CLIENTONLY, PrintWindow};
        const PW_RENDERFULLCONTENT: u32 = 2;
        unsafe {
            PrintWindow(window, self.dc, PW_CLIENTONLY | PW_RENDERFULLCONTENT) != 0
                && GdiFlush() != 0
        }
    }
}

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    size: (i32, i32),
    pixels: *mut u8,
    font_resource: HANDLE,
    font: HFONT,
    atlas_text: std::cell::RefCell<atlas_surface::AtlasText>,
    segments: Vec<POINT>,
    lengths: Vec<u32>,
    presented_content: Option<RECT>,
}

impl Surface {
    #[cfg(any(test, feature = "diagnostics"))]
    fn pixel(&self, x: i32, y: i32) -> [u8; 4] {
        if !(0..self.size.0).contains(&x) || !(0..self.size.1).contains(&y) {
            return [0; 4];
        }
        let index = y as usize * self.size.0 as usize + x as usize;
        unsafe { *self.pixels.cast::<[u8; 4]>().add(index) }
    }

    fn content_rect(&self) -> RECT {
        let (width, height) = (self.size.0 as usize, self.size.1 as usize);
        let pixels = unsafe { std::slice::from_raw_parts(self.pixels, width * height * 4) };
        content_rect(pixels, width, height, false)
    }

    fn new(width: i32, height: i32) -> io::Result<Self> {
        unsafe {
            let screen = GetDC(ptr::null_mut());
            if screen.is_null() {
                return Err(io::Error::last_os_error());
            }
            let dc = CreateCompatibleDC(screen);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..mem::zeroed()
                },
                ..mem::zeroed()
            };
            let mut pixels = ptr::null_mut();
            let bitmap = CreateDIBSection(
                screen,
                &info,
                DIB_RGB_COLORS,
                &mut pixels,
                ptr::null_mut(),
                0,
            );
            ReleaseDC(ptr::null_mut(), screen);
            if dc.is_null() || bitmap.is_null() || pixels.is_null() {
                let error = io::Error::last_os_error();
                if !bitmap.is_null() {
                    DeleteObject(bitmap);
                }
                if !dc.is_null() {
                    DeleteDC(dc);
                }
                return Err(error);
            }
            let old_bitmap = SelectObject(dc, bitmap);
            let mut font_count = 0;
            let font_resource = AddFontMemResourceEx(
                crate::GEOLOGICA.as_ptr().cast_mut().cast(),
                crate::GEOLOGICA.len() as u32,
                ptr::null(),
                &mut font_count,
            );
            let font = CreateFontW(
                -13,
                0,
                0,
                0,
                FW_NORMAL as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                ANTIALIASED_QUALITY as u32,
                0,
                wide("Geologica").as_ptr(),
            );
            Ok(Self {
                dc,
                bitmap,
                old_bitmap,
                size: (width, height),
                pixels: pixels.cast(),
                font_resource,
                font,
                atlas_text: Default::default(),
                segments: Vec::new(),
                lengths: Vec::new(),
                presented_content: None,
            })
        }
    }

    fn draw(&mut self, frame: Frame<'_>, [ox, oy]: [i32; 2], compact: bool) -> RECT {
        let [left, top, right, bottom] = frame.view.clip;
        let full = [ox, oy, ox + self.size.0, oy + self.size.1];
        let clip = [
            left.clamp(ox, full[2]),
            top.clamp(oy, full[3]),
            right.clamp(ox, full[2]),
            bottom.clamp(oy, full[3]),
        ];
        let poi_clip = if frame.view.large && !frame.settings.poi_in_clip {
            full
        } else {
            clip
        };
        let contour_clip = if frame.view.large && !frame.settings.contour_in_clip {
            full
        } else {
            clip
        };
        let bounds = RECT {
            left: 0,
            top: 0,
            right: self.size.0,
            bottom: self.size.1,
        };
        let project = |position| pixel_point(project_position(frame.view, frame.player, position));
        let mut sprites = Vec::new();
        unsafe {
            let fill = CreateSolidBrush(TRANSPARENT_PIXEL);
            FillRect(self.dc, &bounds, fill);
            DeleteObject(fill);
            let save = SaveDC(self.dc);
            // Keep projection, rounding and label collisions in game coordinates.
            SetViewportOrgEx(self.dc, -ox, -oy, ptr::null_mut());
            SetBkMode(self.dc, TRANSPARENT as i32);
            if !self.font.is_null() {
                SelectObject(self.dc, self.font);
            }

            let segments = &mut self.segments;
            segments.clear();
            let contour_layer = SaveDC(self.dc);
            let [left, top, right, bottom] = contour_clip;
            IntersectClipRect(self.dc, left, top, right, bottom);
            for &[start, end] in frame.contour.iter().filter(|_| frame.settings.contour) {
                let (a, b) = (project(start), project(end));
                if (a.x != b.x || a.y != b.y)
                    && a.x.max(b.x) >= left
                    && a.x.min(b.x) < right
                    && a.y.max(b.y) >= top
                    && a.y.min(b.y) < bottom
                {
                    segments.extend([a, b]);
                }
            }
            if !segments.is_empty() {
                let lengths = &mut self.lengths;
                lengths.resize(segments.len() / 2, 2);
                // The one-pixel pen avoids GDI widening every terrain segment.
                let pen = CreatePen(PS_SOLID, 1, CONTOUR_CORE);
                let old = SelectObject(self.dc, pen);
                PolyPolyline(
                    self.dc,
                    segments.as_ptr(),
                    lengths.as_ptr(),
                    lengths.len() as u32,
                );
                SelectObject(self.dc, old);
                DeleteObject(pen);
            }
            RestoreDC(self.dc, contour_layer);

            let [left, top, right, bottom] = poi_clip;
            IntersectClipRect(self.dc, left, top, right, bottom);
            for route in frame.routes.iter().filter(|route| route.path.len() > 1) {
                let path: Vec<_> = route.path.iter().copied().map(project).collect();
                let width = i32::from(frame.settings.routes.thickness.clamp(1, 10));
                let [r, g, b] = route.color;
                for (width, color) in [(width + 2, rgb(30, 23, 12)), (width, rgb(r, g, b))] {
                    let pen = CreatePen(PS_SOLID, width, color);
                    let old = SelectObject(self.dc, pen);
                    Polyline(self.dc, path.as_ptr(), path.len() as i32);
                    SelectObject(self.dc, old);
                    DeleteObject(pen);
                }
            }
            let mut labels = Vec::new();
            let selected = frame
                .points
                .iter()
                .filter(|point| frame.selected == Some(point.id));
            let others = frame
                .points
                .iter()
                .filter(|point| frame.selected != Some(point.id));
            for point in selected.chain(others) {
                if frame.settings.routes.hide_reached
                    && matches!(point.style.as_str(), "abyss_crack" | "abyss_pit")
                    && frame.reached.contains(&point.id)
                {
                    continue;
                }
                let style = frame.settings.style(&point.style);
                if !style.show || style.size == 0 || frame.view.icon_scale == 0.0 {
                    continue;
                }
                let projected = project_position(frame.view, frame.player, point.position);
                let location = pixel_point(projected);
                if location.x < left
                    || location.x >= right
                    || location.y < top
                    || location.y >= bottom
                {
                    continue;
                }
                let color = match point.kind {
                    Kind::Boss | Kind::BossArena => rgb(255, 125, 127),
                    Kind::Quest => rgb(255, 210, 116),
                    Kind::Exit => rgb(151, 232, 178),
                    Kind::Waypoint => rgb(132, 209, 255),
                    Kind::Checkpoint => rgb(192, 167, 255),
                    Kind::Other | Kind::Landmark => rgb(224, 234, 238),
                };
                let selected = frame.selected == Some(point.id);
                let sprite_side =
                    (f32::from(frame.settings.icon_size(style)) * frame.view.icon_scale * 1.5)
                        .round()
                        .clamp(3.0, 112.0) as i32;
                let icon_radius = if let Some(cell) = style.cell
                    && frame.atlas.is_some_and(|atlas| atlas.contains(cell))
                {
                    sprites.push((location, cell, sprite_side));
                    sprite_side / 2
                } else {
                    let radius = if frame.settings.uniform_icons {
                        sprite_side / 2
                    } else if selected {
                        5
                    } else {
                        3
                    };
                    self.dot(location, color, radius);
                    radius
                };
                let major = point.kind != Kind::Other || point.style == "other";
                if selected || frame.view.large && major {
                    let label = wide(&point.name);
                    self.label(
                        [projected[0] + (icon_radius + 3) as f32, projected[1] - 7.0],
                        &label[..label.len() - 1],
                        color,
                        (poi_clip, false),
                        &mut labels,
                    );
                }
                if let Some(sockets) = point.sockets.filter(|&count| count > 0)
                    && (!frame.settings.routes.hide_sockets_near
                        || !frame.reached_sockets.contains(&point.id))
                {
                    let text = wide(&sockets.to_string());
                    let [x, y] = frame
                        .settings
                        .routes
                        .socket_offset
                        .map(|offset| offset.clamp(-2048, 2048));
                    self.label(
                        [
                            projected[0] + (icon_radius + 3 + x) as f32,
                            projected[1] + y as f32,
                        ],
                        &text[..text.len() - 1],
                        if sockets >= 5 {
                            rgb(255, 40, 40)
                        } else {
                            rgb(255, 255, 255)
                        },
                        (poi_clip, true),
                        &mut labels,
                    );
                }
            }
            RestoreDC(self.dc, save);
            GdiFlush();
            let pixels = std::slice::from_raw_parts_mut(
                self.pixels,
                self.size.0 as usize * self.size.1 as usize * 4,
            );
            let content = if compact {
                let mut content =
                    content_rect(pixels, self.size.0 as usize, self.size.1 as usize, true);
                for (at, _, side) in &sprites {
                    let x = at.x - side / 2;
                    let y = at.y - side / 2;
                    let sprite = RECT {
                        left: x.max(left) - ox,
                        top: y.max(top) - oy,
                        right: (x + side).min(right) - ox,
                        bottom: (y + side).min(bottom) - oy,
                    };
                    if sprite.left < sprite.right && sprite.top < sprite.bottom {
                        content = if content.right == 0 {
                            sprite
                        } else {
                            union_rect(content, sprite)
                        };
                    }
                }
                if content.right == 0 {
                    content.right = 1;
                    content.bottom = 1;
                }
                for row in content.top as usize..content.bottom as usize {
                    let start = (row * self.size.0 as usize + content.left as usize) * 4;
                    let bytes = (content.right - content.left) as usize * 4;
                    normalize_gdi_alpha(&mut pixels[start..start + bytes]);
                }
                content
            } else {
                normalize_gdi_alpha(pixels);
                bounds
            };
            if let Some(atlas) = frame.atlas {
                for (at, cell, side) in sprites.into_iter().rev() {
                    let x = at.x - side / 2;
                    let y = at.y - side / 2;
                    for row in y.max(top)..(y + side).min(bottom) {
                        for col in x.max(left)..(x + side).min(right) {
                            let source = atlas.sample(
                                cell,
                                ((col - x) * 64 / side) as usize,
                                ((row - y) * 64 / side) as usize,
                            );
                            if source[3] != 0 {
                                let index = ((row - oy) as usize * self.size.0 as usize
                                    + (col - ox) as usize)
                                    * 4;
                                blend(&mut pixels[index..index + 4], source);
                            }
                        }
                    }
                }
            }
            content
        }
    }

    fn dot(&self, at: POINT, color: u32, radius: i32) {
        unsafe {
            let brush = CreateSolidBrush(color);
            let pen = CreatePen(PS_SOLID, 1, rgb(16, 23, 26));
            let old_brush = SelectObject(self.dc, brush);
            let old_pen = SelectObject(self.dc, pen);
            Ellipse(
                self.dc,
                at.x - radius,
                at.y - radius,
                at.x + radius + 1,
                at.y + radius + 1,
            );
            SelectObject(self.dc, old_pen);
            SelectObject(self.dc, old_brush);
            DeleteObject(pen);
            DeleteObject(brush);
        }
    }

    fn label(
        &self,
        [x, y]: [f32; 2],
        text: &[u16],
        color: u32,
        (clip, background): ([i32; 4], bool),
        occupied: &mut Vec<[f32; 4]>,
    ) {
        let mut size = SIZE { cx: 0, cy: 0 };
        unsafe { GetTextExtentPoint32W(self.dc, text.as_ptr(), text.len() as i32, &mut size) };
        let [left, top, right, bottom] = clip.map(|edge| edge as f32);
        let width = size.cx as f32;
        let x = if x + width >= right {
            (x - width - 16.0).max(left)
        } else {
            x
        };
        let label_right = x + width + 1.0;
        let label_bottom = y + size.cy as f32;
        // Ignore floating-point noise when two edges touch.
        const EDGE_EPSILON: f32 = 1.0 / 1024.0;
        if y < top
            || label_bottom > bottom
            || occupied.iter().any(|&[left, top, right, bottom]| {
                (label_right.min(right) - x.max(left)) > EDGE_EPSILON
                    && (label_bottom.min(bottom) - y.max(top)) > EDGE_EPSILON
            })
        {
            return;
        }
        occupied.push([x, y, label_right, label_bottom]);
        let POINT { x, y } = pixel_point([x, y]);
        unsafe {
            if background {
                let brush = CreateSolidBrush(rgb(18, 18, 18));
                let background = RECT {
                    left: x,
                    top: y,
                    right: x + size.cx + 2,
                    bottom: y + size.cy,
                };
                FillRect(self.dc, &background, brush);
                DeleteObject(brush);
            }
            SetTextColor(self.dc, rgb(14, 14, 14));
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                TextOutW(self.dc, x + dx, y + dy, text.as_ptr(), text.len() as i32);
            }
            SetTextColor(self.dc, color);
            TextOutW(self.dc, x, y, text.as_ptr(), text.len() as i32);
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old_bitmap);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
            DeleteObject(self.font);
            if !self.font_resource.is_null() {
                RemoveFontMemResourceEx(self.font_resource);
            }
        }
    }
}

fn project_position(view: View, player: Position, point: Position) -> [f32; 2] {
    let dx = point.x - player.x;
    let dy = point.y - player.y;
    let dz = (point.z - player.z) / crate::offsets::GRID_TO_WORLD;
    [
        view.center[0] + view.scale * (dx - dy) * 0.78043,
        view.center[1] + view.scale * (dz - dx - dy) * 0.62524,
    ]
}

fn pixel_point([x, y]: [f32; 2]) -> POINT {
    POINT {
        x: x.round() as i32,
        y: y.round() as i32,
    }
}

fn normalize_gdi_alpha(pixels: &mut [u8]) {
    const fn dib_color(color: u32) -> u32 {
        (color.swap_bytes() >> 8) & 0x00ff_ffff
    }
    const CORE: u32 = dib_color(CONTOUR_CORE);
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let color = u32::from_le_bytes(*pixel) & 0x00ff_ffff;
        *pixel = match color {
            TRANSPARENT_PIXEL => 0,
            CORE => u32::from_le_bytes([126, 116, 100, 174]),
            _ => color | 0xff00_0000,
        }
        .to_le_bytes();
    }
}

fn union_rect(a: RECT, b: RECT) -> RECT {
    RECT {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

fn content_rect(pixels: &[u8], width: usize, height: usize, gdi: bool) -> RECT {
    const BLOCK: usize = 128;
    let nonempty = |bytes: &[u8]| {
        bytes
            .as_chunks::<16>()
            .0
            .iter()
            .any(|block| *block != [0; 16])
    };
    let (mut left, mut top) = (width, height);
    let (mut right, mut bottom) = (0, 0);
    for (y, row) in pixels.chunks_exact(width * 4).enumerate() {
        let blocks = row.chunks(BLOCK * 4);
        let contains_content =
            |block: &[u8]| {
                if gdi {
                    const RGB: u128 = 0x00ff_ffff_00ff_ffff_00ff_ffff_00ff_ffff;
                    const CLEAR: u128 = 0x0001_0001_0001_0001_0001_0001_0001_0001;
                    let (words, tail) = block.as_chunks::<16>();
                    words
                        .iter()
                        .any(|word| u128::from_le_bytes(*word) & RGB != CLEAR)
                        || tail.as_chunks::<4>().0.iter().any(|word| {
                            u32::from_le_bytes(*word) & 0x00ff_ffff != TRANSPARENT_PIXEL
                        })
                } else {
                    nonempty(block) || block[block.len() / 16 * 16..].iter().any(|&byte| byte != 0)
                }
            };
        if let Some(first) = blocks.clone().position(contains_content) {
            let trailing = blocks.rev().position(contains_content).unwrap();
            left = left.min(first * BLOCK);
            right = right.max((width.div_ceil(BLOCK) - trailing) * BLOCK);
            top = top.min(y);
            bottom = y + 1;
        }
    }
    if bottom == 0 {
        return RECT {
            left: 0,
            top: 0,
            right: i32::from(!gdi),
            bottom: i32::from(!gdi),
        };
    }
    RECT {
        left: left as i32,
        top: (top / BLOCK * BLOCK) as i32,
        right: right.min(width) as i32,
        bottom: (bottom.div_ceil(BLOCK) * BLOCK).min(height) as i32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_atlas_redraws_once_after_prices_or_focus_loss() {
        let mut shown = Presented::default();
        let mut scene = crate::atlas_revealer::Scene::default();
        let bounds = Bounds {
            x: 0,
            y: 0,
            width: 800,
            height: 600,
        };
        let draw = || crate::atlas_revealer::FrameUpdate::Draw(Default::default());
        assert!(shown.atlas(bounds, draw()).is_some());
        assert!(shown.atlas(bounds, draw()).is_none());
        assert!(shown.prices(false));
        assert!(!shown.prices(false));
        assert!(shown.prices(true));
        shown.clear(&mut scene);
        assert!(shown.atlas(bounds, draw()).is_some());
        assert!(shown.atlas(bounds, draw()).is_none());
        shown.clear(&mut scene);
        assert!(shown.atlas(bounds, draw()).is_some());
        assert!(shown.atlas(bounds, draw()).is_none());
    }

    #[cfg(feature = "diagnostics")]
    #[test]
    fn report_does_not_capture_when_the_game_window_is_gone() {
        let capture = ReportWindow {
            hwnd: 0,
            pid: std::process::id(),
            bounds: Bounds {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            },
            overlay: None,
        };
        assert!(capture.screenshot().is_err());
    }

    #[test]
    fn overlay_resolves_the_bundled_geologica_font() {
        let surface = Surface::new(32, 32).unwrap();
        assert!(!surface.font_resource.is_null());
        assert!(!surface.font.is_null());
        let mut face = [0; 64];
        let length = unsafe {
            let old = SelectObject(surface.dc, surface.font);
            let length = GetTextFaceW(surface.dc, face.len() as i32, face.as_mut_ptr());
            SelectObject(surface.dc, old);
            length
        };
        assert!(length > 0);
        let face = String::from_utf16_lossy(&face[..length as usize]);
        assert!(face.starts_with("Geologica"), "{face}");
    }

    #[test]
    fn waypoint_overlap_is_stable_while_panning_at_different_scales() {
        let surface = Surface::new(256, 128).unwrap();
        let old_font = unsafe { SelectObject(surface.dc, surface.font) };
        let waypoint = Position {
            x: 1511.5,
            y: 1207.5,
            z: 0.0,
        };
        let checkpoint = Position {
            x: 1564.5,
            y: 1186.5,
            z: 5.0,
        };
        let touching_scale = 61.0 / (74.0 * 0.78043);
        for (scale, visible) in [
            (0.9, 1),
            (1.05, 1),
            (touching_scale, 2),
            (1.0630889, 2),
            (1.35, 2),
        ] {
            let view = View {
                clip: [0, 0, 256, 128],
                center: [72.0, 64.0],
                scale,
                large: true,
                icon_scale: 1.0,
            };
            for step in 0..100 {
                let player = Position {
                    x: waypoint.x + step as f32 * 0.125,
                    y: waypoint.y - step as f32 * 0.0625,
                    z: 0.0,
                };
                let mut labels = Vec::new();
                for (point, text) in [(checkpoint, "Checkpoint"), (waypoint, "Waypoint")] {
                    let [x, y] = project_position(view, player, point);
                    let text = wide(text);
                    surface.label(
                        [x + 11.0, y - 7.0],
                        &text[..text.len() - 1],
                        rgb(132, 209, 255),
                        (view.clip, false),
                        &mut labels,
                    );
                }
                assert_eq!(labels.len(), visible, "scale {scale}, step {step}");
            }
        }
        unsafe { SelectObject(surface.dc, old_font) };
    }

    #[test]
    fn vertically_touching_labels_stay_visible_during_subpixel_motion() {
        let surface = Surface::new(160, 96).unwrap();
        let old_font = unsafe { SelectObject(surface.dc, surface.font) };
        let text = wide("Waypoint");
        let text = &text[..text.len() - 1];
        for (gap, visible) in [(21.75, 1), (22.0, 2), (22.25, 2)] {
            for step in 0..16 {
                let y = 16.0 + step as f32 / 16.0;
                let mut labels = Vec::new();
                for y in [y, y + gap] {
                    surface.label(
                        [16.0, y],
                        text,
                        rgb(132, 209, 255),
                        ([0, 0, 160, 96], false),
                        &mut labels,
                    );
                }
                assert_eq!(labels.len(), visible, "gap {gap}, step {step}");
            }
        }
        unsafe { SelectObject(surface.dc, old_font) };
    }

    #[test]
    fn transparent_gdi_pixels_stay_clear_before_blending_sprites() {
        let mut pixels = [1, 0, 1, 255, 163, 153, 81, 0, 184, 169, 147, 0];
        super::normalize_gdi_alpha(&mut pixels);
        assert_eq!(pixels, [0, 0, 0, 0, 163, 153, 81, 255, 126, 116, 100, 174]);
    }

    #[test]
    fn partial_updates_cover_old_content_and_pixels_at_the_bitmap_edge() {
        let (width, height) = (263, 137);
        let mut pixels = vec![0; width * height * 4];
        let coordinates = |r: RECT| [r.left, r.top, r.right, r.bottom];
        let first = (2 * width + 131) * 4 + 3;
        pixels[first] = 174;
        let previous = content_rect(&pixels, width, height, false);
        assert_eq!(coordinates(previous), [128, 0, 256, 128]);
        pixels[first] = 0;
        *pixels.last_mut().unwrap() = 255;
        let current = content_rect(&pixels, width, height, false);
        assert_eq!(coordinates(current), [256, 128, 263, 137]);
        assert_eq!(
            coordinates(union_rect(previous, current)),
            [128, 0, 263, 137]
        );
        pixels.fill(0);
        let empty = content_rect(&pixels, width, height, false);
        assert_eq!(coordinates(union_rect(current, empty)), [0, 0, 263, 137]);
    }

    #[test]
    fn compact_bounds_ignore_gdi_clear_pixels_and_keep_black_at_the_right_edge() {
        let mut pixels = [1, 0, 1, 255].repeat(129);
        assert_eq!(content_rect(&pixels, 129, 1, true).right, 0);
        pixels[128 * 4..].fill(0);
        let visible = content_rect(&pixels, 129, 1, true);
        assert_eq!(
            [visible.left, visible.top, visible.right, visible.bottom],
            [128, 0, 129, 1]
        );
    }

    #[test]
    fn stale_clip_cannot_draw_outside_a_shrunk_surface() {
        let mut surface = Surface::new(32, 32).unwrap();
        let path = std::env::temp_dir().join(format!(
            "truesightofexile-sprite-{}.png",
            std::process::id()
        ));
        let mut encoder = png::Encoder::new(std::fs::File::create(&path).unwrap(), 64, 64);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&vec![255; 64 * 64 * 4]).unwrap();
        writer.finish().unwrap();
        let atlas = Atlas::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();

        let mut settings = Settings::default();
        settings.styles.get_mut("quest").unwrap().cell = Some([0, 0]);
        let player = Position {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        surface.draw(
            Frame {
                player,
                view: View {
                    clip: [0, 0, 128, 128],
                    center: [80.0, 80.0],
                    scale: 1.0,
                    large: true,
                    icon_scale: 1.0,
                },
                contour: &[],
                points: &[Point::fixture(1, player, Kind::Quest)],
                routes: &[],
                selected: None,
                atlas: Some(&atlas),
                settings: &settings,
                reached_sockets: &Default::default(),
                reached: &Default::default(),
            },
            [0, 0],
            false,
        );
        let pixels = unsafe { std::slice::from_raw_parts(surface.pixels, 32 * 32 * 4) };
        assert!(pixels.iter().all(|&channel| channel == 0));
    }

    #[test]
    fn minimap_crops_the_window_and_large_map_restores_it() {
        let mut overlay = message_window();
        unsafe {
            SetWindowLongPtrW(overlay.window, GWL_EXSTYLE, WS_EX_LAYERED as isize);
        }
        let bounds = Bounds {
            x: -12000,
            y: -12000,
            width: 320,
            height: 180,
        };
        let player = Position {
            x: 0.,
            y: 0.,
            z: 0.,
        };
        let mut settings = Settings::default();
        settings.contour = true;
        settings.contour_in_clip = false;
        let contour = [[player, Position { x: 20., ..player }]];
        for large in [false, true, false] {
            overlay
                .draw_combined(
                    bounds,
                    Frame {
                        player,
                        view: View {
                            clip: [200, 20, 300, 120],
                            center: [250., 70.],
                            scale: 1.,
                            large,
                            icon_scale: 1.,
                        },
                        contour: &contour,
                        points: &[],
                        routes: &[],
                        selected: None,
                        atlas: None,
                        settings: &settings,
                        reached_sockets: &Default::default(),
                        reached: &Default::default(),
                    },
                )
                .unwrap();
            let surface = overlay.surface.as_ref().unwrap();
            assert_eq!(surface.size, if large { (320, 180) } else { (100, 100) });
            let index = if large { 70 * 320 + 250 } else { 50 * 100 + 50 };
            assert_eq!(unsafe { *surface.pixels.add(index * 4 + 3) }, 174);
            #[cfg(feature = "diagnostics")]
            {
                let pixels = overlay
                    .report_window(overlay.window, bounds)
                    .overlay
                    .unwrap();
                assert_eq!(pixels[70 * 320 + 250][3], 174);
                assert_eq!(pixels[0], [0; 4]);
            }
        }
    }

    pub(super) fn message_window() -> Overlay {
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
        Overlay {
            window,
            surface: None,
            contour_layer: None,
            split_enabled: false,
            #[cfg(feature = "diagnostics")]
            dynamic_bounds: None,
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
        let mut overlay = message_window();
        overlay.registered_hotkey = Some(SETTINGS_ALTERNATE as i32);
        overlay.last_working_hotkey = parse_hotkey("F10");
        for (language, paused, flags) in [
            (Language::Ru, false, 0),
            (Language::Ru, true, TRAY_RADAR_PAUSED),
            (Language::En, true, TRAY_ENGLISH | TRAY_RADAR_PAUSED),
            (Language::En, false, TRAY_ENGLISH),
        ] {
            overlay.set_tray_presentation(language, paused);
            assert_eq!(
                unsafe { GetWindowLongPtrW(overlay.window, GWLP_USERDATA) },
                flags
            );
        }
        unsafe {
            assert_ne!(PostMessageW(overlay.window, WM_COMMAND, TOGGLE_RADAR, 0), 0);
            assert_ne!(PostMessageW(overlay.window, WM_COMMAND, SETTINGS, 0), 0);
            assert_ne!(
                PostMessageW(overlay.window, WM_HOTKEY, SETTINGS_ALTERNATE, 0),
                0
            );
        }
        let actions = overlay.pump().unwrap();
        assert!(actions.toggle_radar);
        assert!(actions.settings);
        assert!(actions.toggle_settings);
    }

    #[test]
    fn held_key_cannot_toggle_again_during_reregistration() {
        let mut overlay = message_window();
        overlay.last_working_hotkey = parse_hotkey("F10");
        overlay.registered_hotkey = Some(SETTINGS as i32);
        assert!(overlay.accept_settings_press(SETTINGS));
        overlay.registered_hotkey = Some(SETTINGS_ALTERNATE as i32);
        assert!(!overlay.accept_settings_press(SETTINGS_ALTERNATE));
        overlay.held_settings_key = None;
        assert!(!overlay.accept_settings_press(SETTINGS));
        assert!(overlay.accept_settings_press(SETTINGS_ALTERNATE));
    }

    #[test]
    fn occupied_hotkey_keeps_the_previous_binding() {
        let mut overlay = message_window();
        let keys = (1..=11).map(|key| format!("Ctrl+Alt+Shift+F{key}"));
        let previous = keys
            .clone()
            .find(|key| overlay.set_input_active(true, key) == Some(true))
            .expect("a test hotkey is available");
        let previous_id = overlay.registered_hotkey;
        let occupied = keys
            .filter(|key| key != &previous)
            .find(|key| {
                let (modifiers, key) = parse_hotkey(key).unwrap();
                unsafe { RegisterHotKey(ptr::null_mut(), 42, modifiers, key) != 0 }
            })
            .expect("a second test hotkey is available");
        let installed = overlay.set_input_active(true, &occupied);
        unsafe { UnregisterHotKey(ptr::null_mut(), 42) };
        assert_eq!(installed, Some(false));
        assert_eq!(overlay.registered_hotkey, previous_id);
        assert_eq!(overlay.last_working_hotkey, parse_hotkey(&previous));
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
}
#[cfg(test)]
pub(crate) fn check_reward_labels(bounds: Bounds, frame: &crate::atlas_revealer::Frame) {
    let surface = Surface::new(bounds.width, bounds.height).unwrap();
    surface.draw_atlas(frame).unwrap();
    for mark in &frame.marks {
        let crate::atlas_revealer::Mark::Label { at, .. } = mark else {
            panic!()
        };
        assert!(surface.pixel(at[0], at[1])[3] > 0);
    }
}
