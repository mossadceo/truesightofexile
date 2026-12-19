use crate::{
    atlas_revealer::{
        journal::{Discovery, DiscoveryAction, Journal, JournalView, RouteStatus},
        ritual::Planner,
    },
    connection::ConnectionStatus,
    memory::wide,
    settings::{Language, Settings},
};
use gpui_kit::{
    component::{Theme, ThemeMode, TitleBar},
    *,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    collections::BTreeMap,
    io, mem,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
    Storage::FileSystem::{MoveFileExW, ReplaceFileW},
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
    path: Arc<PathBuf>,
    shared: Arc<Mutex<State>>,
}

struct State {
    #[cfg(feature = "diagnostics")]
    report: Option<(PathBuf, Language)>,
    #[cfg(feature = "diagnostics")]
    report_open: bool,
    #[cfg(feature = "diagnostics")]
    report_error: Option<String>,
    language: Language,
    preset_dialog: bool,
    capturing_hotkey: bool,
    connection_status: ConnectionStatus,
    radar_hidden: bool,
    radar_in_hub: bool,
    profile_status: String,
    pending: Option<Settings>,
    reloaded: Option<(Settings, bool)>,
    dirty: Option<(Option<Instant>, Arc<Settings>)>,
    save_job: Option<(Arc<Settings>, std::thread::JoinHandle<io::Result<Vec<u8>>>)>,
    closing: bool,
    source: Option<Vec<u8>>,
    unavailable_hotkey: Option<String>,
    overlay_game: usize,
    desktop: Option<(i32, i32)>,
    revision: u64,
    ritual: Option<Arc<Planner>>,
    hideouts: Journal,
    hideout_binding_revision: u64,
    ritual_paths: BTreeMap<Vec<[i32; 2]>, usize>,
    current: Option<Settings>,
    ritual_hwnd: usize,
    ritual_anchor: Option<crate::overlay::Bounds>,
}

pub fn launch(settings: Settings, path: PathBuf, source: Option<Vec<u8>>) -> io::Result<()> {
    gpui_kit::application()
        .with_assets(SettingsAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            if let Err(error) = cx
                .text_system()
                .add_fonts(vec![std::borrow::Cow::Borrowed(crate::GEOLOGICA)])
            {
                crate::overlay::settings_error(&error.to_string());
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
                    path: Arc::new(path.clone()),
                    shared: Arc::new(Mutex::new(State {
                        #[cfg(feature = "diagnostics")]
                        report: None,
                        #[cfg(feature = "diagnostics")]
                        report_open: false,
                        #[cfg(feature = "diagnostics")]
                        report_error: None,
                        language: lang,
                        preset_dialog: false,
                        capturing_hotkey: false,
                        connection_status: ConnectionStatus::default(),
                        radar_hidden: false,
                        radar_in_hub: false,
                        profile_status: lang
                            .text("Автосохранение включено", "Autosave enabled")
                            .into(),
                        pending: None,
                        reloaded: None,
                        dirty: None,
                        save_job: None,
                        closing: false,
                        source,
                        unavailable_hotkey: None,
                        overlay_game: 0,
                        desktop: None,
                        revision: 0,
                        ritual: None,
                        hideouts: Journal::load(path.with_extension("hideouts.json")),
                        hideout_binding_revision: 0,
                        ritual_paths: BTreeMap::new(),
                        current: Some(settings.clone()),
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
                let view = cx.new(|_| View::new(editor.clone(), &settings, path.clone()));
                let (done, finished) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let result = crate::run_radar(settings, path, worker.clone());
                    let message = [
                        result.err().map(|error| error.to_string()),
                        worker.flush(),
                        worker.flush_hideouts(),
                    ]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join("\n");
                    let _ = done.send(message);
                });
                let view_poll = view.clone();
                window
                    .spawn(cx, async move |cx| {
                        let mut revision = 0;
                        let mut ritual_window = None;
                        loop {
                            cx.background_executor()
                                .timer(Duration::from_millis(50))
                                .await;
                            match finished.try_recv() {
                                Ok(message) => {
                                    let _ = cx.update(|_, cx| {
                                        if !message.is_empty() {
                                            crate::overlay::settings_error(&message);
                                        }
                                        cx.quit();
                                    });
                                    break;
                                }
                                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                    let lang = editor.shared.lock().unwrap().language;
                                    let _ = cx.update(|_, cx| {
                                        crate::overlay::settings_error(lang.text(
                                            "Работа радара прервалась.",
                                            "The radar stopped unexpectedly.",
                                        ));
                                        cx.quit();
                                    });
                                    break;
                                }
                                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                            }
                            let next = editor.shared.lock().unwrap().revision;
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
                crate::overlay::settings_error(&error.to_string());
                cx.quit();
            }
        });
    Ok(())
}

impl Editor {
    fn update_ritual_window(&self, opened: &mut Option<AnyWindowHandle>, cx: &mut App) {
        let (show, anchor, settings) = {
            let shared = self.shared.lock().unwrap();
            (
                shared.ritual.is_some()
                    && shared
                        .current
                        .as_ref()
                        .is_some_and(|settings| settings.atlas_revealer.ritual_planner),
                shared.ritual_anchor,
                opened.is_none().then(|| shared.current.clone()).flatten(),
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
        let Some(settings) = settings else {
            return;
        };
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
                close.change_ritual_settings(|settings| settings.ritual_planner = false);
                false
            });
            cx.new(|_| View::ritual_popup(editor.clone(), &settings))
        }) {
            *opened = Some(window);
        }
    }

    fn ritual_profile(&self) -> Option<Settings> {
        self.shared.lock().unwrap().current.clone()
    }

    fn change_ritual_settings(
        &self,
        change: impl FnOnce(&mut crate::atlas_revealer::settings::AtlasSettings),
    ) {
        let mut shared = self.shared.lock().unwrap();
        if shared.closing {
            return;
        }
        let Some(mut settings) = shared.current.clone() else {
            return;
        };
        change(&mut settings.atlas_revealer);
        let full = matches!(shared.reloaded, Some((_, true)));
        shared.reloaded = Some((settings.clone(), full));
        stage_settings(&mut shared, settings);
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

    pub fn place_ritual(&self, bounds: crate::overlay::Bounds) {
        self.shared.lock().unwrap().ritual_anchor = Some(bounds);
    }

    pub(crate) fn update_hideouts(
        &self,
        binding: u64,
        discovered: impl IntoIterator<Item = Discovery>,
        maps: &BTreeMap<[i32; 2], &str>,
        status: impl Fn([i32; 2]) -> RouteStatus,
    ) {
        let mut state = self.shared.lock().unwrap();
        if state.hideout_binding_revision == binding
            && state.hideouts.observe_maps(discovered, maps, status)
        {
            state.revision += 1;
        }
    }

    pub(crate) fn hideout_view(&self) -> JournalView {
        self.shared.lock().unwrap().hideouts.view()
    }

    pub(crate) fn hideout_connection(&self, connected: bool) {
        let mut state = self.shared.lock().unwrap();
        state.hideouts.connection(connected);
        state.hideout_binding_revision += 1;
        state.revision += 1;
    }

    pub(crate) fn clear_live_hideouts(&self) {
        let mut state = self.shared.lock().unwrap();
        if state.hideouts.clear_live() {
            state.revision += 1;
        }
    }

    pub(crate) fn hideout_binding(&self) -> (u64, Vec<[i32; 2]>) {
        let state = self.shared.lock().unwrap();
        (state.hideout_binding_revision, state.hideouts.routes())
    }

    pub(crate) fn hideout_route_names(&self) -> BTreeMap<[i32; 2], String> {
        self.shared.lock().unwrap().hideouts.route_names()
    }

    pub(crate) fn edit_hideout(&self, action: DiscoveryAction) {
        let mut state = self.shared.lock().unwrap();
        state.hideouts.edit_discovery(action);
        state.revision += 1;
    }

    fn flush_hideouts(&self) -> Option<String> {
        let mut state = self.shared.lock().unwrap();
        let lang = state.language;
        state.hideouts.flush(lang)
    }

    pub fn set_ritual(&self, planner: Option<Arc<Planner>>) {
        let mut shared = self.shared.lock().unwrap();
        if (shared.ritual.is_none() && planner.is_none())
            || matches!((&shared.ritual, &planner), (Some(old), Some(new)) if Arc::ptr_eq(old, new))
        {
            return;
        }
        let old = std::mem::take(&mut shared.ritual_paths);
        if let Some(new) = &planner {
            for chain in &new.paths {
                if let Some((_, &color)) = old.iter().find(|(path, _)| path.ends_with(&chain.grid))
                {
                    shared.ritual_paths.insert(chain.grid.clone(), color);
                }
            }
        }
        shared.ritual = planner;
        shared.revision += 1;
    }

    pub fn ritual(&self) -> (Option<Arc<Planner>>, BTreeMap<Vec<[i32; 2]>, usize>) {
        let shared = self.shared.lock().unwrap();
        (shared.ritual.clone(), shared.ritual_paths.clone())
    }

    pub fn toggle_ritual_path(&self, path: &[[i32; 2]]) {
        let mut shared = self.shared.lock().unwrap();
        if shared.ritual_paths.remove(path).is_none()
            && shared
                .ritual
                .as_ref()
                .is_some_and(|planner| planner.paths.iter().any(|chain| chain.grid == path))
        {
            let count = crate::atlas_revealer::ritual::COLORS.len();
            let color = (0..count)
                .find(|color| !shared.ritual_paths.values().any(|used| used == color))
                .unwrap_or_else(|| shared.ritual_paths.len() % count);
            shared.ritual_paths.insert(path.to_vec(), color);
        }
        shared.revision += 1;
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
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn take_reload(&self) -> Option<(Settings, bool)> {
        self.shared.lock().unwrap().reloaded.take()
    }
    pub fn publish(&self, settings: Settings) -> bool {
        let mut state = self.shared.lock().unwrap();
        if state.closing || state.reloaded.is_some() {
            return false;
        }
        stage_settings(&mut state, settings);
        true
    }

    pub fn poll_settings(&self, now: Instant) -> Option<Settings> {
        let mut state = self.shared.lock().unwrap();
        let lang = state.language;
        if state.hideouts.poll(now, lang) {
            state.revision += 1;
        }
        if state
            .save_job
            .as_ref()
            .is_some_and(|(_, job)| job.is_finished())
        {
            let (settings, job) = state.save_job.take().unwrap();
            let message = match apply_save(&mut state, &settings, join_save(job)) {
                Ok(()) if state.dirty.is_some() => state.profile_status.clone(),
                Ok(()) => state
                    .language
                    .text("Изменения сохранены", "Changes saved")
                    .into(),
                Err(error) => {
                    if error.kind() == io::ErrorKind::AlreadyExists
                        && let Some((due, _)) = &mut state.dirty
                    {
                        *due = None;
                    }
                    format!(
                        "{}: {error}",
                        state.language.text("Ошибка сохранения", "Save failed")
                    )
                }
            };
            if state.profile_status != message {
                state.profile_status = message;
                state.revision += 1;
            }
        }
        if state.save_job.is_none()
            && let Some((due, settings)) = &mut state.dirty
            && due.is_some_and(|time| now >= time)
        {
            *due = Some(now + Duration::from_secs(1));
            let settings = Arc::clone(settings);
            let snapshot = Arc::clone(&settings);
            let path = Arc::clone(&self.path);
            let expected = state.source.clone();
            let job = std::thread::spawn(move || save(&path, &snapshot, expected.as_deref()));
            state.save_job = Some((settings, job));
        }
        state.pending.take()
    }

    fn flush(&self) -> Option<String> {
        let job = {
            let mut state = self.shared.lock().unwrap();
            state.closing = true;
            state.save_job.take()
        };
        if let Some((settings, job)) = job {
            let result = join_save(job);
            let mut state = self.shared.lock().unwrap();
            let _ = apply_save(&mut state, &settings, result);
        }
        let (settings, expected, lang) = {
            let state = self.shared.lock().unwrap();
            let (_, settings) = state.dirty.as_ref()?;
            (Arc::clone(settings), state.source.clone(), state.language)
        };
        let error = save(self.path(), &settings, expected.as_deref()).err()?;
        let failed = lang.text("Ошибка сохранения", "Save failed");
        Some(match recovery_copy(&settings) {
            Ok(path) => format!(
                "{failed}: {error}\n{}: {}",
                lang.text("Копия изменений", "Recovery copy"),
                path.display()
            ),
            Err(recovery) => {
                format!(
                    "{failed}: {error}\n{}: {recovery}",
                    lang.text(
                        "Не удалось сохранить копию",
                        "Could not save a recovery copy"
                    )
                )
            }
        })
    }

    pub fn reload(&self, force: bool) -> Result<Option<Settings>, Box<dyn std::error::Error>> {
        let state = self.shared.lock().unwrap();
        if state.save_job.is_some() {
            if force {
                return Err(state
                    .language
                    .text(
                        "Дождитесь завершения сохранения и повторите загрузку.",
                        "Wait for the current save to finish, then reload again.",
                    )
                    .into());
            }
            return Ok(None);
        }
        if state.dirty.is_some() && !force {
            return Ok(None);
        }
        let revision = state.revision;
        let expected = state.source.clone();
        drop(state);
        let source = Settings::profile_source(self.path())?;
        if source == expected && !force {
            return Ok(None);
        }
        let settings = Settings::from_source(self.path(), source.as_deref())?;
        let mut state = self.shared.lock().unwrap();
        if state.revision != revision
            || state.source != expected
            || state.closing
            || state.save_job.is_some()
        {
            if force {
                return Err(state
                    .language
                    .text(
                        "Настройки изменились. Повторите загрузку.",
                        "Settings changed. Retry reload.",
                    )
                    .into());
            }
            return Ok(None);
        }
        let lang = settings.language;
        state.language = lang;
        state.profile_status = if let Some((_, dirty)) = &state.dirty {
            let path = recovery_copy(dirty)?;
            format!(
                "{}: {}",
                lang.text("Копия несохранённых изменений", "Copy of unsaved changes"),
                path.display()
            )
        } else {
            lang.text("Настройки прочитаны", "Settings reloaded").into()
        };
        state.source = source;
        state.pending = (!force).then(|| settings.clone());

        state.dirty = None;
        state.reloaded = Some((settings.clone(), true));
        state.current = Some(settings.clone());
        state.revision += 1;
        Ok(Some(settings))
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
        let s = self.shared.lock().unwrap();
        (s.connection_status, s.profile_status.clone())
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

    pub fn toggle_overlay(&self, game: HWND, bounds: crate::overlay::Bounds) {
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
        if !game.is_null() && crate::overlay::exists(game) {
            unsafe {
                SetForegroundWindow(game);
            }
        }
        unsafe {
            ShowWindow(self.hwnd(), SW_HIDE);
        }
    }
}

fn join_save(job: std::thread::JoinHandle<io::Result<Vec<u8>>>) -> io::Result<Vec<u8>> {
    job.join()
        .map_err(|_| io::Error::other("Profile save worker stopped unexpectedly"))?
}

fn apply_save(
    state: &mut State,
    settings: &Arc<Settings>,
    result: io::Result<Vec<u8>>,
) -> io::Result<()> {
    state.source = Some(result?);
    if state
        .dirty
        .as_ref()
        .is_some_and(|(_, current)| Arc::ptr_eq(current, settings))
    {
        state.dirty = None;
    }
    Ok(())
}

fn stage_settings(state: &mut State, settings: Settings) {
    state.pending = Some(settings.clone());
    state.current = Some(settings.clone());
    state.language = settings.language;
    state.dirty = Some((
        Some(Instant::now() + Duration::from_millis(180)),
        Arc::new(settings),
    ));
    state.profile_status = state
        .language
        .text("Изменения применены", "Changes applied")
        .into();
    state.revision += 1;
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

fn save(path: &Path, profile: &Settings, expected: Option<&[u8]>) -> io::Result<Vec<u8>> {
    let conflict = profile.language.text(
        "Файл изменён на диске. Перечитайте настройки через меню в трее.",
        "The profile changed on disk. Reload settings from the tray menu.",
    );
    let mut bytes = serde_json::to_vec_pretty(profile)?;
    bytes.push(b'\n');
    write_checked(path, &bytes, expected, conflict, profile.language)?;
    Ok(bytes)
}

pub(crate) fn write_checked(
    path: &Path,
    bytes: &[u8],
    expected: Option<&[u8]>,
    conflict: &str,
    lang: Language,
) -> io::Result<()> {
    use std::{fs::OpenOptions, io::Write};
    let check_source = || {
        if Settings::profile_source(path)?.as_deref() != expected {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, conflict));
        }
        Ok(())
    };
    check_source()?;
    let time = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp = path.with_extension(format!("{}-{time}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        check_source()?;
        replace_checked(path, &temp, expected, lang)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temp);
    }
    result
}

fn replace_checked(
    path: &Path,
    temp: &Path,
    expected: Option<&[u8]>,
    lang: Language,
) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .canonicalize()?;
    let path = parent.join(
        path.file_name()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?,
    );
    let temp = parent.join(
        temp.file_name()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?,
    );
    let path_wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let temp_wide: Vec<_> = temp.as_os_str().encode_wide().chain([0]).collect();
    let Some(expected) = expected else {
        return if unsafe { MoveFileExW(temp_wide.as_ptr(), path_wide.as_ptr(), 0) } != 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        };
    };
    // Keep the displaced bytes if another editor writes after the final check.
    let backup = temp.with_extension("backup.json");
    let backup_wide: Vec<_> = backup.as_os_str().encode_wide().chain([0]).collect();
    if unsafe {
        ReplaceFileW(
            path_wide.as_ptr(),
            temp_wide.as_ptr(),
            backup_wide.as_ptr(),
            0,
            ptr::null_mut(),
            ptr::null_mut(),
        )
    } == 0
    {
        let error = io::Error::last_os_error();
        return Err(io::Error::other(format!("{error} ({})", backup.display())));
    }
    if std::fs::read(&backup).is_ok_and(|displaced| displaced == expected) {
        let _ = std::fs::remove_file(backup);
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "{} {}",
                lang.text(
                    "Внешние изменения сохранены в копии:",
                    "External changes were preserved in:"
                ),
                backup.display()
            ),
        ))
    }
}

fn export_preset(path: &Path, profile: &Path, bytes: &[u8], lang: Language) -> io::Result<()> {
    let journal = profile.with_extension("hideouts.json");
    for profile in [profile, journal.as_path()] {
        let same_name =
            path.file_name()
                .zip(profile.file_name())
                .is_some_and(|(name, profile_name)| {
                    name.to_string_lossy().to_lowercase()
                        == profile_name.to_string_lossy().to_lowercase()
                });
        let same_directory =
            path.parent()
                .zip(profile.parent())
                .is_some_and(|(parent, profile_parent)| {
                    parent.canonicalize().ok().is_some_and(|parent| {
                        profile_parent
                            .canonicalize()
                            .is_ok_and(|profile_parent| parent == profile_parent)
                    })
                });
        if path == profile
            || same_name && same_directory
            || path
                .canonicalize()
                .ok()
                .is_some_and(|path| profile.canonicalize().is_ok_and(|profile| profile == path))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                lang.text(
                    "Выберите файл вне профиля и журнала радара.",
                    "Choose a file other than the radar profile or journal.",
                ),
            ));
        }
    }
    let expected = Settings::profile_source(path)?;
    write_checked(
        path,
        bytes,
        expected.as_deref(),
        lang.text(
            "Файл экспорта изменился. Выберите путь снова.",
            "The export file changed. Choose the path again.",
        ),
        lang,
    )
}

fn recovery_copy(profile: &Settings) -> io::Result<PathBuf> {
    let time = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "truesightofexile-unsaved-{}-{time}.json",
        std::process::id(),
    ));
    save(&path, profile, None)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::{Editor, Language, Settings, State, fit_axis, icon_matches, save};
    use std::{
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };

    #[test]
    fn preset_export_cannot_replace_the_radar_profile() {
        let directory = std::env::temp_dir();
        let profile = directory.join(format!(
            "TrueSightOfExile-Profile-{}.json",
            std::process::id()
        ));
        let export = directory.join(format!(
            "truesightofexile-profile-{}.json",
            std::process::id()
        ));
        assert!(super::export_preset(&export, &profile, b"{}", Language::En).is_err());
        assert!(
            super::export_preset(
                &profile.with_extension("hideouts.json"),
                &profile,
                b"{}",
                Language::En
            )
            .is_err()
        );
        assert!(!export.exists());
    }

    fn editor(path: std::path::PathBuf, source: Option<Vec<u8>>) -> Editor {
        Editor {
            hwnd: 0,
            path: Arc::new(path),
            shared: Arc::new(Mutex::new(State {
                #[cfg(feature = "diagnostics")]
                report: None,
                #[cfg(feature = "diagnostics")]
                report_open: false,
                #[cfg(feature = "diagnostics")]
                report_error: None,
                language: Language::Ru,
                preset_dialog: false,
                capturing_hotkey: false,
                connection_status: Default::default(),
                radar_hidden: false,
                radar_in_hub: false,
                profile_status: String::new(),
                pending: None,
                reloaded: None,
                dirty: None,
                save_job: None,
                closing: false,
                source,
                unavailable_hotkey: None,
                overlay_game: 0,
                desktop: None,
                revision: 0,
                ritual: None,
                hideouts: Default::default(),
                hideout_binding_revision: 0,
                ritual_paths: Default::default(),
                current: None,
                ritual_hwnd: 0,
                ritual_anchor: None,
            })),
        }
    }

    #[test]
    fn automatic_reload_reaches_radar_and_ritual_changes_stay_local() {
        let path = std::env::temp_dir().join(format!("tsoe-refresh-{}.json", std::process::id()));
        let editor = editor(path.clone(), None);
        std::fs::write(&path, br#"{"auto_connect":false}"#).unwrap();
        editor.reload(false).unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(!editor.poll_settings(Instant::now()).unwrap().auto_connect);
        assert!(editor.take_reload().unwrap().1);
        editor.change_ritual_settings(|s| s.ritual_planner = false);
        let (settings, full) = editor.take_reload().unwrap();
        assert!(!full && !settings.atlas_revealer.ritual_planner);
    }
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
    fn ritual_selection_follows_the_remaining_chain_and_clears_on_exit() {
        use crate::atlas_revealer::ritual::{Chain, Planner};

        let editor = editor(std::path::PathBuf::from("radar.json"), None);
        let path = [[1, 1], [2, 2], [3, 3]];
        let planner = |path: &[[i32; 2]]| {
            Arc::new(Planner {
                ready: true,
                paths: vec![Chain {
                    grid: path.to_vec(),
                    label: String::new(),
                    rewards: vec![[None, None]; path.len() - 1],
                }],
                ..Planner::default()
            })
        };
        editor.set_ritual(Some(planner(&path)));
        editor.toggle_ritual_path(&path);
        let initial_color = editor.ritual().1[path.as_slice()];
        editor.set_ritual(Some(planner(&path[1..])));
        assert_eq!(editor.ritual().1.get(&path[1..]), Some(&initial_color));
        assert!(!editor.ritual().1.contains_key(path.as_slice()));
        editor.set_ritual(None);
        assert!(editor.ritual().1.is_empty());
    }

    #[test]
    fn settings_save_replaces_profile_and_preserves_other_fields() {
        let path = std::env::temp_dir().join(format!(
            "truesightofexile-settings-test-{}.json",
            std::process::id()
        ));
        let mut profile = Settings::default();
        let source = save(&path, &profile, None).unwrap();
        profile.hide_hubs = false;
        save(&path, &profile, Some(&source)).unwrap();
        let updated = Settings::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(!updated.hide_hubs);
        assert_eq!(updated.style("ritual").cell, Some([8, 40]));
    }

    #[test]
    fn overlay_placement_respects_the_work_area() {
        assert_eq!(fit_axis(780, 640, 0, 1050), 410);
        assert_eq!(fit_axis(-50, 640, 0, 1050), 0);
        assert_eq!(fit_axis(10, 640, 0, 600), 0);
    }
    fn wait_for_autosave(editor: &Editor) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while editor
            .shared
            .lock()
            .unwrap()
            .save_job
            .as_ref()
            .is_some_and(|(_, job)| !job.is_finished())
        {
            assert!(Instant::now() < deadline, "autosave did not finish");
            std::thread::sleep(Duration::from_millis(1));
        }
        editor.poll_settings(Instant::now());
    }

    #[test]
    fn completed_autosave_keeps_edits_made_while_writing() {
        let editor = editor(Default::default(), None);
        editor.publish(Settings {
            contour: false,
            ..Settings::default()
        });
        let saved = {
            let state = editor.shared.lock().unwrap();
            std::sync::Arc::clone(&state.dirty.as_ref().unwrap().1)
        };
        editor.publish(Settings {
            contour: true,
            ..Settings::default()
        });
        let mut state = editor.shared.lock().unwrap();
        super::apply_save(&mut state, &saved, Ok(b"first save".to_vec())).unwrap();
        assert_eq!(state.source.as_deref(), Some(b"first save".as_slice()));
        assert!(state.dirty.as_ref().unwrap().1.contour);
    }

    #[test]
    fn replacement_preserves_a_late_external_edit() {
        let dir = std::path::Path::new("target/diagnostics");
        std::fs::create_dir_all(dir).unwrap();
        let profile = dir.join(format!("late-profile-{}.json", std::process::id()));
        let staged = profile.with_extension("tmp");
        let backup = staged.with_extension("backup.json");
        std::fs::write(&profile, b"external edit").unwrap();
        std::fs::write(&staged, b"editor changes").unwrap();

        let error =
            super::replace_checked(&profile, &staged, Some(b"expected"), Language::En).unwrap_err();
        assert!(
            error
                .to_string()
                .contains(backup.file_name().unwrap().to_str().unwrap())
        );
        assert_eq!(std::fs::read(&profile).unwrap(), b"editor changes");
        assert_eq!(std::fs::read(&backup).unwrap(), b"external edit");
        std::fs::remove_file(profile).unwrap();
        std::fs::remove_file(backup).unwrap();
    }

    #[test]
    fn failed_autosave_recovers_at_shutdown() {
        let folder =
            std::env::temp_dir().join(format!("truesightofexile-retry-{}", std::process::id()));
        let path = folder.join("radar.json");
        let editor = editor(path.clone(), None);
        editor.publish(Settings {
            contour: false,
            ..Settings::default()
        });
        editor.poll_settings(Instant::now() + Duration::from_secs(1));
        wait_for_autosave(&editor);
        assert!(editor.presentation().1.contains("Ошибка сохранения"));
        std::fs::create_dir(&folder).unwrap();
        assert!(editor.flush().is_none());
        let saved = Settings::read(&path).unwrap();
        if path.exists() {
            std::fs::remove_file(path).unwrap();
        }
        std::fs::remove_dir(folder).unwrap();
        assert!(!saved.contour);
    }

    #[test]
    fn external_edit_is_preserved_and_reload_recovers_pending_settings() {
        let path = std::env::temp_dir().join(format!(
            "truesightofexile-conflict-{}.json",
            std::process::id()
        ));
        let source = save(&path, &Settings::default(), None).unwrap();
        let editor = editor(path.clone(), Some(source.clone()));
        assert!(editor.publish(Settings {
            contour: false,
            ..Settings::default()
        }));
        let external = Settings {
            hide_hubs: false,
            ..Settings::default()
        };
        save(&path, &external, Some(&source)).unwrap();

        let applied = editor.poll_settings(Instant::now() + Duration::from_secs(1));
        assert!(!applied.unwrap().contour);
        wait_for_autosave(&editor);
        assert!(Settings::read(&path).unwrap().contour);
        assert!(!Settings::read(&path).unwrap().hide_hubs);
        assert!(editor.reload(false).unwrap().is_none());
        editor.poll_settings(Instant::now() + Duration::from_secs(10));
        assert!(editor.shared.lock().unwrap().save_job.is_none());
        let reloaded = editor.reload(true).unwrap().unwrap();
        assert!(!reloaded.hide_hubs);

        let status = editor.presentation().1;
        let recovery = std::path::Path::new(
            status
                .strip_prefix("Копия несохранённых изменений: ")
                .unwrap(),
        );
        assert!(!Settings::read(recovery).unwrap().contour);
        std::fs::remove_file(recovery).unwrap();
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn settings_reach_radar_before_autosave() {
        let path = std::env::temp_dir().join(format!(
            "truesightofexile-live-gpui-{}.json",
            std::process::id()
        ));
        let editor = editor(path.clone(), None);
        let settings = Settings {
            contour: false,
            ..Settings::default()
        };
        editor.publish(settings);
        let now = Instant::now();
        let published = editor.poll_settings(now);
        assert!(!published.unwrap().contour);
        assert!(!path.exists());
        editor.poll_settings(now + Duration::from_secs(1));
        wait_for_autosave(&editor);
        assert!(!Settings::read(&path).unwrap().contour);
        std::fs::remove_file(path).unwrap();
    }
}
