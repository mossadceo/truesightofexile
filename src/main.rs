#![windows_subsystem = "windows"]

mod atlas;
mod atlas_revealer;
mod branding;
#[cfg(feature = "diagnostics")]
mod bug_reports;
mod connection;
mod display;
mod expedition;
mod game;
mod map_ui;
mod memory;
mod navigation;
mod offsets;
mod overlay;
mod platform;
mod poi;
mod radar;
mod radar_encounters;
mod resources;
mod route_presets;
mod settings;
mod settings_window;

pub(crate) static GEOLOGICA: &[u8] = include_bytes!("../data/Geologica.ttf");

#[cfg(feature = "diagnostics")]
use game::Game;
use overlay::Overlay;
use settings::Settings;
#[cfg(feature = "diagnostics")]
use std::sync::mpsc;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let diagnostic = args.iter().skip(1).any(|arg| {
        matches!(
            arg.as_str(),
            "--probe"
                | "--tiles"
                | "--default-config"
                | "--atlas-probe"
                | "--atlas-replay"
                | "--atlas-capture"
                | "--client-build"
        )
    });
    #[cfg(not(feature = "diagnostics"))]
    if diagnostic {
        std::process::exit(2);
    }
    #[cfg(feature = "diagnostics")]
    {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
    if let Err(error) = run(&args, diagnostic) {
        if cfg!(feature = "diagnostics") && diagnostic {
            eprintln!("{error}");
        } else {
            platform::settings_error(&error.to_string());
        }
        std::process::exit(1);
    }
}

fn run(args: &[String], _diagnostic: bool) -> Result<(), Box<dyn std::error::Error>> {
    resources::verify()?;
    #[cfg(feature = "diagnostics")]
    if args.iter().any(|arg| arg == "--default-config") {
        println!("{}", serde_json::to_string_pretty(&Settings::default())?);
        return Ok(());
    }
    #[cfg(feature = "diagnostics")]
    if args.iter().any(|arg| arg == "--client-build") {
        let window = platform::game_window().ok_or("Path of Exile 2 window not found")?;
        let (_, _, image) = memory::Memory::open(platform::window_pid(window))?;
        println!("{}", game::client_digest(&image));
        return Ok(());
    }
    let config = if let Some(index) = args.iter().position(|arg| arg == "--config") {
        PathBuf::from(args.get(index + 1).ok_or("--config needs a file path")?)
    } else {
        std::env::current_exe()?.with_file_name("radar.json")
    };
    let config = std::path::absolute(config)?;
    let _instance = if _diagnostic {
        None
    } else {
        let Some(instance) = settings_window::Instance::start(&config)? else {
            return Ok(());
        };
        Some(instance)
    };
    let source = Settings::profile_source(&config)?;
    let settings = Settings::from_source(&config, source.as_deref())?;
    platform::set_dpi_awareness();
    #[cfg(feature = "diagnostics")]
    if _diagnostic {
        let dump_tiles = args.iter().any(|arg| arg == "--tiles");
        if let Some(i) = args.iter().position(|a| a == "--atlas-replay") {
            return atlas_revealer::replay(
                std::path::Path::new(
                    args.get(i + 1)
                        .ok_or("--atlas-replay needs a snapshot file")?,
                ),
                &settings,
            );
        }
        let capture = args.iter().any(|a| a == "--atlas-capture");
        let atlas_probe = capture || args.iter().any(|arg| arg == "--atlas-probe");
        let window = platform::game_window().ok_or("Path of Exile 2 window not found")?;
        let game = Game::attach(platform::window_pid(window))?;
        let bounds = platform::game_bounds(window).ok_or("Game window has no client area")?;
        if atlas_probe {
            return atlas_revealer::probe(
                &game,
                game.world().ok_or("World unavailable")?,
                bounds,
                &settings,
                capture,
            );
        }
        let session = game.session().ok_or("No supported in-game state found")?;
        return radar::probe(&game, session, bounds, &settings, dump_tiles);
    }

    settings_window::launch(settings, config, source)?;
    Ok(())
}

fn run_radar(
    mut settings: Settings,
    config: PathBuf,
    editor: settings_window::Editor,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut radar = radar::Radar::new(&settings, &config);
    let mut overlay = Overlay::new(&config)?;
    #[cfg(feature = "diagnostics")]
    bug_reports::start_run();
    let mut tray_presentation = (settings.language, false);
    overlay.set_tray_presentation(tray_presentation.0, tray_presentation.1);
    let mut connection = connection::Connection::default();
    let mut last_window = None;
    let mut shown = overlay::Presented::default();
    let mut frame_deadline = None::<Instant>;
    let mut frame_interval = Duration::from_millis(16);
    let mut frame_monitor = None;
    let mut last_monitor = None;
    let mut profiles = settings_window::ProfileWatch::default();
    let mut atlas_scene = atlas_revealer::Scene::default();
    let mut expedition = expedition::Checker::default();
    #[cfg(feature = "diagnostics")]
    let mut report_save: Option<mpsc::Receiver<std::io::Result<PathBuf>>> = None;
    #[cfg(feature = "diagnostics")]
    let mut last_report_event = None;
    loop {
        let now = Instant::now();
        let Some(overlay::Actions {
            settings: edit,
            toggle_settings,
            reload,
            toggle_radar,
            #[cfg(feature = "diagnostics")]
            bug_report,
            #[cfg(feature = "diagnostics")]
            run_mark,
        }) = overlay.pump()
        else {
            break;
        };
        if toggle_radar {
            editor.toggle_radar();
        }
        if let Err(error) = profiles.check(&editor, now, reload) {
            platform::settings_error(&error.to_string());
            #[cfg(feature = "diagnostics")]
            bug_reports::event("settings_error", serde_json::json!(error.to_string()));
        }
        if let Some(profile) = editor.poll_settings(now) {
            radar.configure(&settings, &profile, &config, reload);
            if settings.atlas_revealer != profile.atlas_revealer
                || settings.language != profile.language
            {
                atlas_scene.invalidate_settings();
            }
            settings = profile;
        }
        let (radar_paused, _) = editor.radar_visibility();
        if tray_presentation != (settings.language, radar_paused) {
            tray_presentation = (settings.language, radar_paused);
            overlay.set_tray_presentation(settings.language, radar_paused);
        }
        let previous = connection.status();
        connection.update(settings.auto_connect, now);
        let status = connection.status();
        if previous != status {
            editor.set_connection_status(status);
            #[cfg(feature = "diagnostics")]
            bug_reports::event("connection", serde_json::json!(format!("{status:?}")));
        }
        let target = connection.window();
        let current_window = target.map(platform::ClientWindow::handle);
        let attached = current_window.zip(connection.game());
        #[cfg(feature = "diagnostics")]
        let diagnostic_window = current_window.or_else(platform::game_window);
        #[cfg(feature = "diagnostics")]
        {
            use serde_json::json;
            if let Some(result) = report_save.as_ref().map(mpsc::Receiver::try_recv) {
                match result {
                    Ok(Ok(path)) => {
                        report_save = None;
                        editor.offer_report(path, settings.language);
                    }
                    Ok(Err(error)) => {
                        report_save = None;
                        editor.offer_report_error(error.to_string());
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        report_save = None;
                        editor.offer_report_error("Report writer stopped".into());
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                }
            }
            let run_mark = run_mark
                && diagnostic_window.is_some_and(platform::active)
                && !editor.capturing_hotkey();
            let report = bug_report && report_save.is_none() && !editor.report_open();
            if run_mark || report {
                let context = attached.and_then(|(window, game)| {
                    let session = game.session()?;
                    let area = game.area(session.world)?;
                    let player = game.position(session.render);
                    let bounds = platform::game_bounds(window)?;
                    let view = game.map_view(session, bounds.width, bounds.height, &settings, None);
                    Some((session, json!({
                        "code": area.code, "name": area.name, "instance": session.world.hash, "hub": area.hub,
                        "client": game.diagnostic_client(),
                        "player": player.map(|p| [p.x, p.y, p.z]),
                        "view": view.map(map_ui::View::diagnostic),
                    })))
                });
                let report_window = diagnostic_window;
                let bounds = report_window.and_then(platform::visible_game_bounds);
                let state = json!({
                    "connection": format!("{:?}", editor.presentation().0),
                    "area": context.as_ref().map(|(_, area)| area),
                    "terrain_candidates": context.as_ref().and_then(|(session, _)| bug_reports::current_terrain(session.world.hash)),
                    "entity_scan": context.as_ref().and_then(|(session, _)| bug_reports::current_scan(session.world.hash)),
                    "bounds": bounds.map(|b| [b.x, b.y, b.width, b.height]),
                    "radar_paused": radar_paused,
                    "radar_frame_visible": shown.radar_view().is_some(),
                    "radar": context.as_ref().and_then(|(session,_)| radar.diagnostics(*session)),
                    "atlas": context.and_then(|(session, _)| atlas_scene.diagnostics(session.world)),
                "atlas_marks": shown.atlas_frame().map(|frame| json!({
                        "total": frame.marks.len(), "sample": frame.marks.iter().take(128).map(|mark| format!("{mark:?}")).collect::<Vec<_>>(),
                    })),
                });
                let mut screenshot = report_window
                    .zip(bounds)
                    .map(|(window, bounds)| overlay.report_window(window, bounds));
                if report {
                    report_save = Some(
                        bug_reports::Capture::new(&settings, state.clone()).save(screenshot.take()),
                    );
                }
                if run_mark {
                    bug_reports::mark(state, screenshot);
                }
            }
        }
        if last_window != target {
            if last_window.is_some() {
                editor.game_lost();
            }
            last_window = target;
            #[cfg(feature = "diagnostics")]
            bug_reports::event("area", serde_json::Value::Null);
            radar.disconnect();
            editor.set_radar_in_hub(false);
            shown.hide(&overlay, &mut atlas_scene);
            atlas_scene.reset_world();
            editor.set_ritual(None);
        }
        if edit {
            editor.show_standalone();
        }
        let ritual_focused = settings.atlas_revealer.enabled && editor.ritual_focused();
        if toggle_settings
            && let Some((window, _)) = attached
            && (platform::active(window) || editor.focused_overlay() || ritual_focused)
            && let Some(bounds) = platform::game_bounds(window)
        {
            editor.toggle_overlay(window, bounds);
        }
        let game_focused = current_window.is_some_and(platform::active);
        editor.sync_visibility();
        let active = game_focused || editor.focused_overlay() || ritual_focused;
        #[cfg(feature = "diagnostics")]
        overlay.set_report_hotkey(
            diagnostic_window.is_some_and(platform::active)
                && !editor.capturing_hotkey()
                && !editor.report_open(),
        );
        if settings.atlas_revealer.enabled {
            editor.sync_ritual_visibility(active);
        }
        if let Some(available) = overlay.set_input_active(
            active,
            if editor.capturing_hotkey() || editor.preset_dialog_active() {
                ""
            } else {
                &settings.settings_hotkey
            },
        ) {
            editor.set_hotkey_available(&settings.settings_hotkey, available);
        }
        let update = expedition.update(
            settings.expedition,
            settings.language,
            target.filter(|_| game_focused),
            now,
        );
        if let Some(status) = update.status {
            editor.set_expedition(status);
        }
        if let Some(expedition::Prices {
            bounds,
            frame,
            changed,
        }) = update.prices
        {
            if shown.prices(changed) {
                overlay.draw_atlas(bounds, frame)?;
            }
            std::thread::sleep(Duration::from_millis(16));
            continue;
        }
        if matches!(shown, overlay::Presented::Prices) {
            shown.hide(&overlay, &mut atlas_scene);
        }
        let Some((window, game)) = attached else {
            shown.hide(&overlay, &mut atlas_scene);
            std::thread::sleep(Duration::from_millis(80));
            continue;
        };
        if !active {
            #[cfg(feature = "diagnostics")]
            if !matches!(shown, overlay::Presented::Hidden) {
                bug_reports::event("overlay_hidden", serde_json::json!("focus"));
            }
            shown.hide(&overlay, &mut atlas_scene);

            std::thread::sleep(Duration::from_millis(80));
            continue;
        }
        let atlas_session = atlas_scene.world_session(game, settings.atlas_revealer.enabled, now);

        let checked_session = atlas_session.or(radar.world_session());
        if checked_session
            .is_some_and(|session| game.passive_tree_visible(session) && game.is_current(session))
        {
            #[cfg(feature = "diagnostics")]
            if !matches!(shown, overlay::Presented::Hidden) {
                bug_reports::event("overlay_hidden", serde_json::json!("passive_tree"));
            }
            shown.hide(&overlay, &mut atlas_scene);
            editor.set_ritual(None);
            std::thread::sleep(Duration::from_millis(16).saturating_sub(now.elapsed()));
            continue;
        }

        if settings.atlas_revealer.enabled
            && let Some(bounds) = platform::game_bounds(window)
            && let Some(session) = atlas_session
            && let Some(frame) = atlas_scene.frame(
                game,
                session,
                bounds,
                &settings.atlas_revealer,
                settings.language,
                now,
                &editor,
            )
        {
            if let Some(frame) = shown.atlas(bounds, frame) {
                overlay.draw_atlas(bounds, frame)?;
            }
            editor.place_ritual(bounds);
            std::thread::sleep(Duration::from_millis(16).saturating_sub(now.elapsed()));
            continue;
        }

        atlas_scene.clear();
        if matches!(shown, overlay::Presented::Atlas(..)) {
            shown.hide(&overlay, &mut atlas_scene);
            editor.set_ritual(None);
        } else if settings.atlas_revealer.enabled {
            editor.set_ritual(None);
        }

        if last_monitor.is_none_or(|at| now - at >= Duration::from_millis(350)) {
            last_monitor = Some(now);
            let monitor = platform::radar_monitor(window);
            if frame_monitor != Some(monitor) {
                frame_monitor = Some(monitor);
                frame_interval = platform::radar_frame_interval(monitor);
                frame_deadline = None;
            }
        }
        radar.prepare(game, &settings, now);
        editor.set_radar_in_hub(radar.in_hub());
        if radar_paused {
            #[cfg(feature = "diagnostics")]
            if shown.radar_view().is_some() {
                bug_reports::event("overlay_hidden", serde_json::json!("paused"));
            }
            shown.hide(&overlay, &mut atlas_scene);
            std::thread::sleep(Duration::from_millis(16));
            continue;
        }

        if let Some(bounds) = platform::game_bounds(window)
            && let Some(update) = radar.frame(game, &settings, bounds, checked_session, now)
        {
            if shown.radar(bounds, &update.frame, update.changed) {
                overlay.draw(bounds, update.frame, update.contour)?;
            }
        } else {
            shown.hide(&overlay, &mut atlas_scene);
        }
        #[cfg(feature = "diagnostics")]
        if last_report_event.is_none_or(|last| now - last >= Duration::from_secs(1)) {
            last_report_event = Some(now);
            radar.log_frame(shown.radar_view());
        }
        if shown.radar_view().is_some() {
            let deadline = frame_deadline
                .map(|previous| previous + frame_interval)
                .filter(|deadline| *deadline > now)
                .unwrap_or(now + frame_interval);
            frame_deadline = Some(deadline);
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
        } else {
            frame_deadline = None;
            std::thread::sleep(Duration::from_millis(16).saturating_sub(now.elapsed()));
        }
    }
    #[cfg(feature = "diagnostics")]
    if let Some(save) = report_save {
        save.recv()??;
    }
    Ok(())
}
