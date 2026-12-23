//! Application lifetime, input and scheduling. Feature modules own their
//! data and jobs. All Win32 overlay calls stay on this worker thread.
mod cadence;
mod presentation;
#[cfg(feature = "diagnostics")]
mod reports;
mod screen;

use crate::{
    atlas_revealer::Scene as Atlas,
    connection::Connection,
    display::Bounds,
    expedition,
    game::{Game, WorldSession},
    overlay::Overlay,
    platform::{self, ClientWindow},
    profiles::{Active, ProfileWatch, Store},
    radar::Radar,
    settings::{Language, Settings},
    settings_window::Editor,
    shell::{Actions, Shell},
};
use cadence::Cadence;
use presentation::{Delivery, Mode, Presenter};
use screen::{Focus, Hidden, Layer};
use std::{io, sync::Arc, time::Instant};

struct Runtime {
    settings: Arc<Settings>,
    profile: ProfileWatch,
    editor: Editor,
    connection: Connection,
    shell: Shell,
    overlay: Overlay,
    tray: (Language, bool),
    presenter: Presenter,
    cadence: Cadence,
    expedition: expedition::Checker,
    radar: Radar,
    atlas: Atlas,
    #[cfg(feature = "diagnostics")]
    reports: reports::Reports,
}

pub fn start(profile: Store, editor: Editor) -> std::sync::mpsc::Receiver<String> {
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let message = supervise(&profile, || run(profile.clone(), editor));
        let _ = done.send(message);
    });
    finished
}

/// The last accepted edit belongs to the profile, even if the worker has to
/// unwind before its next autosave tick. Wait for writes before GPUI quits.
fn supervise(
    profile: &Store,
    run: impl FnOnce() -> io::Result<()> + std::panic::UnwindSafe,
) -> String {
    let language = profile.current().language;
    let failure = match std::panic::catch_unwind(run) {
        Ok(result) => result.err().map(|error| error.to_string()),
        Err(_) => Some(
            language
                .text(
                    "Работа радара прервалась.",
                    "The radar stopped unexpectedly.",
                )
                .to_owned(),
        ),
    };
    [failure, profile.flush()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n")
}

fn run(profile: Store, editor: Editor) -> io::Result<()> {
    let Active { settings, icons } = profile.active();
    let shell = Shell::new(profile.path())?;
    let tray = (settings.language, false);
    shell.set_tray_presentation(tray.0, tray.1);
    let mut app = Runtime {
        radar: Radar::new(icons),
        settings,
        profile: ProfileWatch::start(profile),
        editor,
        shell,
        overlay: Overlay::new(),
        tray,
        connection: Connection::default(),
        presenter: Presenter::default(),
        cadence: Cadence::default(),
        expedition: expedition::Checker::default(),
        atlas: Atlas::default(),
        #[cfg(feature = "diagnostics")]
        reports: reports::Reports::start(),
    };
    while let Some(actions) = app.shell.pump() {
        let start = Instant::now();
        app.tick(actions, start);
        let window = app.connection.window().map(ClientWindow::handle);
        app.cadence.wait(start, app.presenter.mode(), window);
    }
    #[cfg(feature = "diagnostics")]
    app.reports.finish()?;
    Ok(())
}

impl Runtime {
    fn tick(&mut self, actions: Actions, now: Instant) {
        if actions.toggle_radar {
            self.editor.toggle_radar();
        }
        self.apply_settings(actions.reload, now);
        self.update_connection(now);
        let paused = self.editor.radar_visibility().0;
        self.update_tray(paused);
        #[cfg(feature = "diagnostics")]
        self.handle_reports(&actions, paused);
        let focus = self.update_windows(&actions);
        let recovering = self.presenter.recovering();
        let _delivery = self.update_display(focus, paused, now);
        if recovering != self.presenter.recovering() {
            self.editor.set_display_error(self.presenter.recovering());
        }
        #[cfg(feature = "diagnostics")]
        self.record_frame(now, _delivery);
    }

    fn apply_settings(&mut self, reload: bool, now: Instant) {
        let update = self.profile.poll(now, reload);
        if let Some(error) = update.error {
            platform::settings_error(&error);
        }
        if let Some(Active {
            settings: next,
            icons,
        }) = update.active
        {
            self.radar.configure(&self.settings, &next, icons);
            if self.settings.atlas_revealer != next.atlas_revealer
                || self.settings.language != next.language
            {
                self.atlas.invalidate_settings();
            }
            if self.settings.atlas_revealer.enabled && !next.atlas_revealer.enabled {
                self.atlas.clear();
                self.editor.set_ritual(self.atlas.selection(), None);
            }
            self.settings = next;
        }
    }

    fn update_connection(&mut self, now: Instant) {
        let previous = self.connection.status();
        let target = self.connection.window();
        self.connection.update(self.settings.auto_connect, now);
        let status = self.connection.status();
        if previous != status {
            self.editor.set_connection_status(status);
            #[cfg(feature = "diagnostics")]
            crate::bug_reports::event("connection", serde_json::json!(format!("{status:?}")));
        }
        if target != self.connection.window() {
            if target.is_some() {
                self.editor.game_lost();
            }
            self.radar.disconnect();
            self.atlas.reset_world();
            self.presenter.disconnect(&mut self.overlay);
            self.cadence = Cadence::default();
            self.editor.set_display_error(false);
            self.editor.set_radar_in_hub(false);
            self.editor.set_ritual(self.atlas.selection(), None);
            #[cfg(feature = "diagnostics")]
            crate::bug_reports::event("area", serde_json::Value::Null);
        }
    }

    fn update_tray(&mut self, paused: bool) {
        let next = (self.settings.language, paused);
        if self.tray != next {
            self.shell.set_tray_presentation(next.0, next.1);
            self.tray = next;
        }
    }

    fn update_windows(&mut self, actions: &Actions) -> Focus {
        let editor = &self.editor;
        if actions.settings {
            editor.show_standalone();
        }
        let ritual = self.settings.atlas_revealer.enabled && editor.ritual_focused();
        let target = self.connection.window();
        if actions.toggle_settings
            && let Some(game) = target
            && (game.focused() || editor.focused_overlay() || ritual)
            && let Some(bounds) = platform::game_bounds(game.handle())
        {
            editor.toggle_overlay(game.handle(), bounds);
        }
        editor.sync_visibility();
        let focus = Focus::from_windows(
            target.is_some_and(ClientWindow::focused),
            editor.focused_overlay() || ritual,
        );
        let shortcut = if editor.capturing_hotkey() || editor.preset_dialog_active() {
            ""
        } else {
            &self.settings.settings_hotkey
        };
        if let Some(available) = self.shell.set_input_active(focus != Focus::Away, shortcut) {
            editor.set_hotkey_available(&self.settings.settings_hotkey, available);
        }
        focus
    }

    fn update_display(&mut self, focus: Focus, paused: bool, now: Instant) -> Delivery {
        let settings = &self.settings;
        let editor = &self.editor;
        let target = self.connection.window();
        // Quotes can update without an active game or even a working renderer.
        let update = self.expedition.update(
            settings.expedition,
            settings.language,
            target,
            focus == Focus::Game,
            now,
        );
        if let Some(status) = update.status {
            editor.set_expedition(status);
        }
        if self.overlay.lost() {
            self.presenter.failed(&mut self.overlay, now);
            #[cfg(feature = "diagnostics")]
            crate::bug_reports::event(
                "display_error",
                serde_json::json!("render window destroyed"),
            );
        }
        if !self.presenter.ready(now) {
            editor.set_ritual(self.atlas.selection(), None);
            return Delivery::Recovering;
        }

        let radar_world = self.radar.world_session();
        let atlas = &mut self.atlas;
        let radar = &mut self.radar;
        let layer = screen::select(
            focus,
            update.prices,
            || {
                let game = self.connection.game()?;
                let bounds = platform::game_bounds(target?.handle())?;
                let session = settings
                    .atlas_revealer
                    .enabled
                    .then(|| game.world())
                    .flatten();
                Some(World {
                    game,
                    bounds,
                    session,
                    checked: session.or(radar_world),
                })
            },
            |world| world.passive_tree(),
            |world| {
                if !settings.atlas_revealer.enabled {
                    return None;
                }
                atlas.observe(world.game, world.session, now);
                let session = world.session?;
                if self.presenter.mode() != Mode::Atlas {
                    atlas.invalidate_picture();
                }
                for path in editor.take_ritual_toggles() {
                    atlas.toggle_path(&path);
                }
                let frame = atlas.frame(
                    world.game,
                    session,
                    world.bounds,
                    &settings.atlas_revealer,
                    settings.language,
                    now,
                )?;
                Some((world.bounds, frame))
            },
            |world| {
                radar.prepare(world.game, settings, world.session, now);
                let hub = radar.in_hub();
                editor.set_radar_in_hub(hub);
                if paused {
                    return Err(Hidden::Paused);
                }
                if hub && settings.hide_hubs {
                    return Err(Hidden::Hub);
                }
                radar
                    .frame(world.game, settings, world.bounds, world.checked, now)
                    .map(|frame| (world.bounds, frame))
                    .ok_or(Hidden::NoView)
            },
        );
        if settings.atlas_revealer.enabled {
            match &layer {
                Layer::Hidden(Hidden::PassiveTree) => atlas.reset_ritual(),
                // No world was observed when another layer had priority.
                Layer::Prices(_)
                | Layer::Hidden(Hidden::Focus | Hidden::NoGame)
                | Layer::Atlas(..) => (),
                _ => atlas.clear(),
            }
        }
        let delivery = match self.presenter.show(&mut self.overlay, layer, now) {
            Ok(delivery) => delivery,
            Err(_error) => {
                #[cfg(feature = "diagnostics")]
                crate::bug_reports::event("display_error", serde_json::json!(_error.to_string()));
                Delivery::Recovering
            }
        };
        if settings.atlas_revealer.enabled {
            editor.set_ritual(atlas.selection(), self.presenter.atlas_bounds());
        }
        delivery
    }
}

#[derive(Clone, Copy)]
struct World<'a> {
    game: &'a Arc<Game>,
    bounds: Bounds,
    session: Option<WorldSession>,
    checked: Option<WorldSession>,
}

impl World<'_> {
    fn passive_tree(self) -> bool {
        self.checked.is_some_and(|session| {
            self.game.passive_tree_visible(session) && self.game.is_current(session)
        })
    }
}

#[test]
fn worker_unwind_flushes_the_edit_after_an_in_flight_save() {
    use std::{fs, time::Duration};

    let dir = std::path::Path::new("target/diagnostics");
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(format!("runtime-exit-{}.json", std::process::id()));
    fs::write(&path, br#"{"auto_connect":false,"language":"en"}"#).unwrap();
    let profile = Store::open(path.clone()).unwrap();
    let message = supervise(&profile, || {
        let first = profile.current();
        let mut next = (*first).clone();
        next.uniform_icon_size = 22;
        let editing = profile.publish(&first, next).unwrap().settings;
        let mut watch = ProfileWatch::start(profile.clone());
        watch.poll(Instant::now() + Duration::from_secs(2), false);
        let mut latest = (*editing).clone();
        latest.uniform_icon_size = 37;
        profile.publish(&editing, latest).unwrap();
        panic!("simulated worker failure");
    });
    assert_eq!(message, "The radar stopped unexpectedly.");
    assert_eq!(Settings::read(&path).unwrap().uniform_icon_size, 37);
    assert!(profile.flush().is_none());
    fs::remove_file(path).unwrap();
}
