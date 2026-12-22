use crate::{
    atlas_revealer::ritual::Selection,
    connection::ConnectionStatus,
    platform::wide,
    profiles::Store,
    settings::{Language, Settings},
};
use gpui_kit::{
    component::{Theme, ThemeMode, TitleBar},
    *,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    io, mem,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr,
    sync::{Arc, Mutex},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
    System::Threading::CreateMutexW,
    UI::WindowsAndMessaging::*,
};
const CHROME: u32 = 0x121212;
const CANVAS: u32 = 0x161616;
const PANEL: u32 = 0x1b1b1b;
const RAISED: u32 = 0x292929;
const HAIRLINE: u32 = 0x303030;
const CONTROL_EDGE: u32 = 0x696969;
const HEADING_INK: u32 = 0xe5e5e5;
const INK: u32 = 0xcccccc;
const SECONDARY_INK: u32 = 0x858585;
const ACCENT: u32 = 0xd4d4d4;
const ERROR_INK: u32 = HEADING_INK;

#[cfg(feature = "diagnostics")]
mod report;
mod view;
use view::View;

gpui_kit::assets::icon_assets!(ExtraIcons, [Power]);

struct SettingsAssets;

impl AssetSource for SettingsAssets {
    fn load(&self, path: &str) -> Result<Option<std::borrow::Cow<'static, [u8]>>> {
        match ExtraIcons.load(path)? {
            Some(bytes) => Ok(Some(bytes)),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        Ok(paths)
    }
}

pub struct Instance(HANDLE);

impl Instance {
    pub fn start(profile: &Path) -> io::Result<Option<Self>> {
        let handle =
            unsafe { CreateMutexW(ptr::null(), 0, wide("Local\\TruuesightRadar").as_ptr()) };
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
            let name = wide(crate::branding::RADAR_WINDOW_CLASS);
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
                            if PostMessageW(radar, WM_COMMAND, crate::overlay::SETTINGS, 0) == 0 {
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

#[derive(Clone)]
pub struct Editor {
    hwnd: usize,
    profile: Store,
    shared: Arc<Mutex<State>>,
}

struct State {
    expedition: crate::expedition::Status,
    #[cfg(feature = "diagnostics")]
    report: Option<(PathBuf, Language)>,
    #[cfg(feature = "diagnostics")]
    report_open: bool,
    #[cfg(feature = "diagnostics")]
    report_error: Option<String>,
    preset_dialog: bool,
    capturing_hotkey: bool,
    connection_status: ConnectionStatus,
    radar_hidden: bool,
    radar_in_hub: bool,
    unavailable_hotkey: Option<String>,
    overlay_game: usize,
    desktop: Option<(i32, i32)>,
    revision: u64,
    ritual: Selection,
    ritual_toggles: Vec<Vec<[i32; 2]>>,
    display_error: bool,
    ritual_hwnd: usize,
    ritual_anchor: Option<crate::display::Bounds>,
}

pub fn launch(profile: Store) -> io::Result<()> {
    let settings = profile.current();
    gpui_kit::application()
        .with_assets(SettingsAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            if let Err(error) = cx
                .text_system()
                .add_fonts(vec![std::borrow::Cow::Borrowed(crate::GEOLOGICA)])
            {
                crate::platform::settings_error(&error.to_string());
                cx.quit();
                return;
            }
            gpui_kit::component::set_locale(settings.language.text("ru", "en"));
            Theme::change(ThemeMode::Dark, None, cx);
            Theme::update(cx, |theme| {
                theme.font_family = "Geologica".into();
                theme.mono_font_family = "Consolas".into();
                theme.radius = px(8.);
                theme.radius_lg = px(10.);
                let colors = &mut theme.colors;
                colors.primary = rgb(ACCENT).into();
                colors.primary_hover = rgb(HEADING_INK).into();
                colors.primary_active = rgb(0xc0c0c0).into();
                colors.primary_foreground = rgb(CHROME).into();
                colors.accent = rgb(RAISED).into();
                colors.accent_foreground = rgb(INK).into();
                colors.secondary = rgb(PANEL).into();
                colors.secondary_hover = rgb(RAISED).into();
                colors.secondary_active = rgb(RAISED).into();
                colors.secondary_foreground = rgb(INK).into();
                colors.sidebar = rgb(CHROME).into();
                colors.sidebar_accent = rgb(RAISED).into();
                colors.sidebar_accent_foreground = rgb(INK).into();
                colors.sidebar_border = rgb(HAIRLINE).into();
                colors.background = rgb(CANVAS).into();
                colors.foreground = rgb(INK).into();
                colors.muted = rgb(PANEL).into();
                colors.muted_foreground = rgb(SECONDARY_INK).into();
                colors.popover = rgb(PANEL).into();
                colors.popover_foreground = rgb(INK).into();
                colors.input = rgb(CONTROL_EDGE).into();
                colors.border = rgb(HAIRLINE).into();
                colors.ring = rgb(ACCENT).into();
                colors.selection = rgb(0x464646).into();
                colors.switch = rgb(CONTROL_EDGE).into();
                colors.link = rgb(ACCENT).into();
                colors.link_hover = colors.primary_hover;
                colors.link_active = colors.primary_active;
            });
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(960.), px(700.)),
                    cx,
                ))),
                window_min_size: Some(size(px(760.), px(485.))),
                ..TitleBar::window_options()
            };
            if let Err(error) = gpui_kit::open_window(options, cx, move |window, cx| {
                let lang = settings.language;
                window.set_window_title(lang.text(
                    "TrueSight Of Exile — Настройки",
                    "TrueSight Of Exile — Settings",
                ));
                let RawWindowHandle::Win32(native) =
                    HasWindowHandle::window_handle(window).unwrap().as_raw()
                else {
                    unreachable!()
                };
                let hwnd = native.hwnd.get() as HWND;
                unsafe {
                    for (slot, small) in [(ICON_SMALL, true), (ICON_BIG, false)] {
                        SendMessageW(
                            hwnd,
                            WM_SETICON,
                            slot as usize,
                            crate::branding::app_icon(small) as isize,
                        );
                    }
                }
                let editor = Editor {
                    hwnd: native.hwnd.get() as usize,
                    profile: profile.clone(),
                    shared: Arc::new(Mutex::new(State {
                        expedition: Default::default(),
                        #[cfg(feature = "diagnostics")]
                        report: None,
                        #[cfg(feature = "diagnostics")]
                        report_open: false,
                        #[cfg(feature = "diagnostics")]
                        report_error: None,
                        preset_dialog: false,
                        capturing_hotkey: false,
                        connection_status: ConnectionStatus::default(),
                        radar_hidden: false,
                        radar_in_hub: false,
                        unavailable_hotkey: None,
                        overlay_game: 0,
                        desktop: None,
                        revision: 0,
                        ritual: Default::default(),
                        ritual_toggles: Vec::new(),
                        display_error: false,
                        ritual_hwnd: 0,
                        ritual_anchor: None,
                    })),
                };
                let close = editor.clone();
                window.on_window_should_close(cx, move |_, _| {
                    close.hide();
                    false
                });
                let worker = editor.clone();
                let view =
                    cx.new(|_| View::new(editor.clone(), &settings, profile.path().to_owned()));
                let (done, finished) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let result = crate::app::run(profile.clone(), worker);
                    let message = [result.err().map(|error| error.to_string()), profile.flush()]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join("\n");
                    let _ = done.send(message);
                });
                let view_poll = view.clone();
                window
                    .spawn(cx, async move |cx| {
                        let mut revision = (0, 0);
                        let mut ritual_window = None;
                        loop {
                            cx.background_executor()
                                .timer(Duration::from_millis(50))
                                .await;
                            match finished.try_recv() {
                                Ok(message) => {
                                    let _ = cx.update(|_, cx| {
                                        if !message.is_empty() {
                                            crate::platform::settings_error(&message);
                                        }
                                        cx.quit();
                                    });
                                    break;
                                }
                                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                    let lang = editor.profile.current().language;
                                    let _ = cx.update(|_, cx| {
                                        crate::platform::settings_error(lang.text(
                                            "Работа радара прервалась.",
                                            "The radar stopped unexpectedly.",
                                        ));
                                        cx.quit();
                                    });
                                    break;
                                }
                                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                            }
                            let ui_revision = editor.shared.lock().unwrap().revision;
                            let next = (ui_revision, editor.profile.revision());
                            if next != revision {
                                revision = next;
                                if cx
                                    .update(|window, cx| {
                                        view_poll.update(cx, |view, cx| view.sync(window, cx));
                                        editor.update_ritual_window(&mut ritual_window, cx);
                                        #[cfg(feature = "diagnostics")]
                                        editor.open_report(cx);
                                    })
                                    .is_err()
                                {
                                    break;
                                }
                            }
                        }
                    })
                    .detach();
                view
            }) {
                crate::platform::settings_error(&error.to_string());
                cx.quit();
            }
        });
    Ok(())
}

impl Editor {
    pub fn set_expedition(&self, status: crate::expedition::Status) {
        let mut state = self.shared.lock().unwrap();
        state.expedition = status;
        state.revision += 1;
    }

    fn update_ritual_window(&self, opened: &mut Option<AnyWindowHandle>, cx: &mut App) {
        let settings = self.profile.current();
        let (show, anchor) = {
            let state = self.shared.lock().unwrap();
            (
                state.ritual.planner.is_some() && settings.atlas_revealer.ritual_planner,
                state.ritual_anchor,
            )
        };
        if !show {
            if let Some(window) = opened.take() {
                self.shared.lock().unwrap().ritual_hwnd = 0;
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
            return;
        }
        if let Some(window) = opened {
            let _ = window.update(cx, |_, window, _| window.refresh());
            return;
        }
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(660.), px(490.)),
                cx,
            ))),
            window_min_size: Some(size(px(430.), px(260.))),
            is_minimizable: false,
            focus: false,
            show: false,
            kind: WindowKind::Floating,
            ..TitleBar::window_options()
        };
        let editor = self.clone();
        if let Ok((window, _)) = gpui_kit::open_window(options, cx, |window, cx| {
            window.set_window_title("Head of the King");
            if let Ok(handle) = HasWindowHandle::window_handle(window)
                && let RawWindowHandle::Win32(native) = handle.as_raw()
            {
                let hwnd = native.hwnd.get() as HWND;
                editor.shared.lock().unwrap().ritual_hwnd = hwnd as usize;
                unsafe {
                    let placement = anchor.map_or((0, 0, SWP_NOMOVE), |anchor| {
                        (anchor.x + 36, anchor.y + 108, 0)
                    });
                    SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        placement.0,
                        placement.1,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOSIZE | SWP_SHOWWINDOW | placement.2,
                    );
                }
            }
            let close = editor.clone();
            window.on_window_should_close(cx, move |_, _| {
                close
                    .profile
                    .change_ritual_settings(|settings| settings.ritual_planner = false);
                false
            });
            cx.new(|_| View::ritual_popup(editor.clone(), &settings))
        }) {
            *opened = Some(window);
        }
    }

    pub fn ritual_focused(&self) -> bool {
        let hwnd = self.shared.lock().unwrap().ritual_hwnd as HWND;
        !hwnd.is_null() && unsafe { GetForegroundWindow() == hwnd }
    }

    pub fn sync_ritual_visibility(&self, active: bool) {
        let hwnd = self.shared.lock().unwrap().ritual_hwnd as HWND;
        if !hwnd.is_null() && (unsafe { IsWindowVisible(hwnd) } != 0) != active {
            unsafe {
                ShowWindow(hwnd, if active { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
        }
    }

    pub fn place_ritual(&self, bounds: crate::display::Bounds) {
        self.shared.lock().unwrap().ritual_anchor = Some(bounds);
    }

    pub fn set_ritual(&self, selection: &Selection) {
        let mut state = self.shared.lock().unwrap();
        if !state.ritual.same_as(selection) {
            state.ritual = selection.clone();
            if selection.planner.is_none() {
                state.ritual_toggles.clear();
            }
            state.revision += 1;
        }
    }

    fn ritual(&self) -> Selection {
        self.shared.lock().unwrap().ritual.clone()
    }

    fn toggle_ritual_path(&self, path: &[[i32; 2]]) {
        self.shared
            .lock()
            .unwrap()
            .ritual_toggles
            .push(path.to_vec());
    }

    pub fn take_ritual_toggles(&self) -> Vec<Vec<[i32; 2]>> {
        std::mem::take(&mut self.shared.lock().unwrap().ritual_toggles)
    }

    pub fn set_display_error(&self, failed: bool) {
        let mut state = self.shared.lock().unwrap();
        if state.display_error != failed {
            state.display_error = failed;
            state.revision += 1;
        }
    }

    pub fn preset_dialog_active(&self) -> bool {
        self.shared.lock().unwrap().preset_dialog
    }

    fn set_preset_dialog(&self, active: bool) {
        self.shared.lock().unwrap().preset_dialog = active;
    }

    pub fn capturing_hotkey(&self) -> bool {
        self.shared.lock().unwrap().capturing_hotkey
    }

    fn set_hotkey_capture(&self, capturing: bool) {
        let mut state = self.shared.lock().unwrap();
        state.capturing_hotkey = capturing;
        state.revision += 1;
    }

    fn hwnd(&self) -> HWND {
        self.hwnd as HWND
    }
    pub fn hotkey_available(&self, hotkey: &str) -> bool {
        self.shared.lock().unwrap().unavailable_hotkey.as_deref() != Some(hotkey)
    }

    pub fn set_hotkey_available(&self, hotkey: &str, available: bool) {
        let unavailable = (!available).then_some(hotkey);
        let mut state = self.shared.lock().unwrap();
        if state.unavailable_hotkey.as_deref() != unavailable {
            state.unavailable_hotkey = unavailable.map(str::to_owned);
            state.revision += 1;
        }
    }

    pub fn set_connection_status(&self, status: ConnectionStatus) {
        let mut s = self.shared.lock().unwrap();
        if s.connection_status != status {
            s.connection_status = status;
            s.revision += 1;
        }
    }

    pub fn presentation(&self) -> (ConnectionStatus, String) {
        let (connection, failed) = {
            let state = self.shared.lock().unwrap();
            (state.connection_status, state.display_error)
        };
        let status = if failed {
            self.profile
                .current()
                .language
                .text("Восстановление оверлея…", "Restoring overlay…")
                .into()
        } else {
            self.profile.status()
        };
        (connection, status)
    }

    pub fn toggle_radar(&self) {
        let mut state = self.shared.lock().unwrap();
        state.radar_hidden = !state.radar_hidden;
        state.revision += 1;
    }

    pub fn set_radar_in_hub(&self, in_hub: bool) {
        let mut state = self.shared.lock().unwrap();
        if state.radar_in_hub != in_hub {
            state.radar_in_hub = in_hub;
            state.revision += 1;
        }
    }

    pub fn radar_visibility(&self) -> (bool, bool) {
        let state = self.shared.lock().unwrap();
        (state.radar_hidden, state.radar_in_hub)
    }

    pub fn focused_overlay(&self) -> bool {
        let foreground = unsafe { GetForegroundWindow() };
        self.shared.lock().unwrap().overlay_game != 0
            && (foreground.is_null() || foreground == self.hwnd())
    }

    pub fn show_standalone(&self) {
        self.leave_overlay();
        unsafe {
            ShowWindow(self.hwnd(), SW_RESTORE);
            SetForegroundWindow(self.hwnd());
        }
    }

    pub fn toggle_overlay(&self, game: HWND, bounds: crate::display::Bounds) {
        if self.shared.lock().unwrap().overlay_game != 0 {
            self.hide();
            return;
        }
        let mut r: RECT = unsafe { mem::zeroed() };
        unsafe {
            if IsIconic(self.hwnd()) != 0 {
                ShowWindow(self.hwnd(), SW_RESTORE);
            }
            if GetWindowRect(self.hwnd(), &mut r) == 0 {
                return;
            }
        }
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        let mut x = bounds.x + (bounds.width - w) / 2;
        let mut y = bounds.y + (bounds.height - h) / 2;
        unsafe {
            let monitor = MonitorFromWindow(game, MONITOR_DEFAULTTONEAREST);
            let mut info: MONITORINFO = mem::zeroed();
            info.cbSize = mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(monitor, &mut info) != 0 {
                x = fit_axis(x, w, info.rcWork.left, info.rcWork.right);
                y = fit_axis(y, h, info.rcWork.top, info.rcWork.bottom);
            }
            {
                let mut s = self.shared.lock().unwrap();
                s.desktop = Some((r.left, r.top));
                s.overlay_game = game as usize;
                s.revision += 1;
            }
            // Complete the show before transferring focus or checking whether the user left.
            if SetWindowPos(
                self.hwnd(),
                HWND_TOPMOST,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_SHOWWINDOW,
            ) != 0
            {
                SetForegroundWindow(self.hwnd());
            } else {
                self.leave_overlay();
            }
        }
    }

    pub fn game_lost(&self) {
        if self.shared.lock().unwrap().overlay_game != 0 {
            self.show_standalone();
        }
    }

    pub fn sync_visibility(&self) {
        let foreground = unsafe { GetForegroundWindow() };
        let state = self.shared.lock().unwrap();
        let game = state.overlay_game as HWND;
        let close = !game.is_null()
            // Windows can temporarily report no foreground window during activation.
            && !foreground.is_null()
            && foreground != game
            && foreground != self.hwnd()
            && foreground as usize != state.ritual_hwnd
            && !state.preset_dialog;
        drop(state);
        if close {
            unsafe {
                ShowWindow(self.hwnd(), SW_HIDE);
            }
            self.leave_overlay();
        }
    }

    fn leave_overlay(&self) -> HWND {
        let (game, desktop) = {
            let mut s = self.shared.lock().unwrap();
            let desktop = s.desktop.take();
            if desktop.is_some() {
                s.capturing_hotkey = false;
                s.revision += 1;
            }
            (mem::take(&mut s.overlay_game) as HWND, desktop)
        };
        if let Some((x, y)) = desktop {
            unsafe {
                SetWindowPos(
                    self.hwnd(),
                    HWND_NOTOPMOST,
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
        game
    }

    fn hide(&self) {
        self.set_hotkey_capture(false);
        let game = self.leave_overlay();
        if !game.is_null() && crate::platform::exists(game) {
            unsafe {
                SetForegroundWindow(game);
            }
        }
        unsafe {
            ShowWindow(self.hwnd(), SW_HIDE);
        }
    }
}

fn icon_name(key: &str, lang: Language) -> String {
    match key {
        "normal" => "Normal Monster",
        "magic" => "Magic Monster",
        "rare" => "Rare Monster",
        "unique" => "Unique Monster",
        "hidden_monster" => "Hidden Monster",
        "friendly" => "Friendly Monster",
        "boss" => "Boss",
        "boss_arena" => "Boss Arena",
        "pinnacle_inactive" => "Pinnacle Boss (Inactive)",
        "quest" => "Quest Objective",
        "waypoint" => "Waypoint",
        "checkpoint" => "Checkpoint",
        "exit" => "Area Exit",
        "landmark" => "Landmark",
        "stairs" => "Stairs",
        "npc" => "NPC",
        "special_npc" => "Special NPC",
        "chest" => "Chest",
        "magic_chest" => "Magic Chest",
        "rare_chest" => "Rare Chest",
        "supplies_chest" => lang.text("Сундук с припасами", "Supplies Chest"),
        "shrine" => "Shrine",
        "strongbox" => "Strongbox",
        "other" => "Other POIs",
        key => {
            return key
                .split('_')
                .map(|word| {
                    let mut chars = word.chars();
                    chars.next().map_or_else(String::new, |first| {
                        first.to_uppercase().to_string() + chars.as_str()
                    })
                })
                .collect::<Vec<_>>()
                .join(" ");
        }
    }
    .to_owned()
}

fn icon_matches(key: &str, lower_query: &str) -> bool {
    let russian = match key {
        "exit" => "выход из области переход",
        "boss" => "босс",
        "boss_arena" => "арена босса",
        "pinnacle_inactive" => "верховный босс",
        "waypoint" => "путевая точка",
        "checkpoint" => "контрольная точка",
        "quest" => "задание цель задания",
        "landmark" => "ориентир",
        "stairs" => "лестница",
        "npc" | "special_npc" => "персонаж нпс",
        "chest" | "magic_chest" | "rare_chest" => "сундук",
        "supplies_chest" => "сундук с припасами припасы завоеватели conquerors",
        "shrine" => "святилище",
        "strongbox" => "ларец",
        "normal" => "обычный монстр",
        "magic" => "магический монстр",
        "rare" => "редкий монстр",
        "unique" => "уникальный монстр",
        "hidden_monster" => "скрытый монстр",
        "friendly" => "дружественный монстр",
        _ => "",
    };
    key.contains(lower_query)
        || key.replace('_', " ").contains(lower_query)
        || icon_name(key, Language::En)
            .to_lowercase()
            .contains(lower_query)
        || russian.contains(lower_query)
}

fn fit_axis(desired: i32, size: i32, start: i32, end: i32) -> i32 {
    desired.clamp(start, (end - size).max(start))
}

#[cfg(test)]
mod tests {
    use super::{fit_axis, icon_matches};
    #[test]
    fn icon_search_matches_russian_english_and_internal_names() {
        assert!(icon_matches("boss_arena", "arena"));
        assert!(icon_matches("boss_arena", "boss"));
        assert!(!icon_matches("shrine", "arena"));
        for (key, query) in [
            ("exit", "выход"),
            ("boss", "босс"),
            ("supplies_chest", "припасы"),
            ("waypoint", "путевая точка"),
        ] {
            assert!(icon_matches(key, query));
            assert!(icon_matches(key, key));
        }
        assert!(!icon_matches("checkpoint", "exit"));
    }

    #[test]
    fn overlay_placement_respects_the_work_area() {
        assert_eq!(fit_axis(780, 640, 0, 1050), 410);
        assert_eq!(fit_axis(-50, 640, 0, 1050), 0);
        assert_eq!(fit_axis(10, 640, 0, 600), 0);
    }
}
