#![windows_subsystem = "windows"]

mod atlas;
mod atlas_revealer;
mod branding;
#[cfg(feature = "diagnostics")]
mod bug_reports;
mod connection;
mod game;
mod map_ui;
mod memory;
mod navigation;
mod offsets;
mod overlay;
mod poi;
mod radar_encounters;
mod resources;
mod route_presets;
mod settings;
mod settings_window;

pub(crate) static GEOLOGICA: &[u8] = include_bytes!("../data/Geologica.ttf");

use game::{Game, Grid, Kind, Point, Position, Session};
use navigation::RouteSearch;
use overlay::{Frame, Overlay, Route};
use settings::Settings;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::{Arc, mpsc},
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
            overlay::settings_error(&error.to_string());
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
        let window = memory::game_window().ok_or("Path of Exile 2 window not found")?;
        let (_, _, image) = memory::Memory::open(memory::window_pid(window))?;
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
    overlay::set_dpi_awareness();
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
        let window = memory::game_window().ok_or("Path of Exile 2 window not found")?;
        let game = Game::attach(memory::window_pid(window))?;
        let bounds = overlay::game_bounds(window).ok_or("Game window has no client area")?;
        let session = game.session().ok_or("No supported in-game state found")?;
        if atlas_probe {
            return atlas_revealer::probe(&game, session, bounds, &settings, capture);
        }
        let area = game.area(session).ok_or("World area unavailable")?;
        println!(
            "Area {} ({}) hub={}, radar_hidden={}",
            area.name,
            area.code,
            area.hub,
            area.hub && settings.hide_hubs
        );
        if area.hub && settings.hide_hubs && !dump_tiles {
            return Ok(());
        }
        let tiles = game.tile_data(session).unwrap_or_default();
        let scene =
            Scene::read(&game, session, &area, &settings, &tiles).ok_or("Terrain unavailable")?;
        let player = game
            .position(session.render)
            .ok_or("Player position unavailable")?;
        println!(
            "Player {player:?}; map {:?}",
            game.map_view(session, bounds.width, bounds.height, &settings, None)
        );
        let slopes = scene.contour.iter().filter(|[a, b]| a.z != b.z).count();
        println!(
            "Terrain outline: {} segments, {slopes} elevation transitions",
            scene.contour.len()
        );
        let mut search = RouteSearch::default();
        let reached = HashSet::new();
        for point in &scene.points {
            let route = if route_candidate(point, &settings, &reached) {
                let cells = scene.grid.route(
                    player,
                    point.position,
                    &scene.doors,
                    settings.routes.smooth,
                    &mut search,
                );
                scene.grid.route_positions(&cells).len()
            } else {
                0
            };
            println!(
                "{:?}/{} {:?} {} ({} route vertices)",
                point.kind, point.style, point.position, point.name, route
            );
        }
        if dump_tiles {
            for path in game.tile_paths(session).unwrap_or_default() {
                println!("{path}");
            }
        }
        return Ok(());
    }

    settings_window::launch(settings, config, source)?;
    Ok(())
}

fn run_radar(
    mut settings: Settings,
    config: PathBuf,
    editor: settings_window::Editor,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut atlas = load_atlas(&settings, &config);
    let mut overlay = Overlay::new(&config)?;
    #[cfg(feature = "diagnostics")]
    bug_reports::start_run();
    let mut tray_presentation = (settings.language, false);
    overlay.set_tray_presentation(tray_presentation.0, tray_presentation.1);
    let mut connection = connection::Connection::default();
    let mut last_window = None;
    let mut scene: Option<Scene> = None;
    let mut area_session = None;
    let mut area = None;
    let mut remembered = VecDeque::new();
    let mut last_refresh = None;
    let mut last_frame = None;
    let mut last_view = None;
    let mut frame_deadline = None::<Instant>;
    let mut frame_interval = Duration::from_millis(16);
    let mut frame_monitor = None;
    let mut last_check = None;
    let mut profile_check: Option<std::thread::JoinHandle<()>> = None;
    let mut atlas_scene = atlas_revealer::Scene::default();
    let mut atlas_frame = None;
    let mut atlas_world_seen = false;
    let mut atlas_world_absent = None;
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
        let mut updated = editor.poll_settings(now);
        if toggle_radar {
            editor.toggle_radar();
        }
        let check = last_check.is_none_or(|last| now - last >= Duration::from_millis(500));
        if check || reload {
            last_check = Some(now);
            if !reload && profile_check.as_ref().is_none_or(|job| job.is_finished()) {
                let editor = editor.clone();
                profile_check = Some(std::thread::spawn(move || {
                    if let Err(_error) = editor.reload(false) {
                        #[cfg(feature = "diagnostics")]
                        crate::bug_reports::event(
                            "settings_error",
                            serde_json::json!(_error.to_string()),
                        );
                    }
                }));
            }
            if reload {
                match editor.reload(true) {
                    Ok(Some(profile)) => updated = Some(profile),
                    Ok(None) => {}
                    Err(error) => {
                        overlay::settings_error(&error.to_string());
                        #[cfg(feature = "diagnostics")]
                        {
                            eprintln!("Settings reload failed: {error}");
                            bug_reports::event(
                                "settings_error",
                                serde_json::json!(error.to_string()),
                            );
                        }
                    }
                }
            }
        }
        if let Some(profile) = updated.take() {
            if reload || settings.atlas != profile.atlas {
                atlas = load_atlas(&profile, &config);
            }
            let routes_changed = settings.show_routes != profile.show_routes
                || settings.routes != profile.routes
                || profile.styles.iter().any(|(key, style)| {
                    let old = settings.style(key);
                    (old.path, old.show, old.size == 0, old.color)
                        != (style.path, style.show, style.size == 0, style.color)
                });
            if routes_changed && let Some(scene) = &mut scene {
                scene.last_job = None;
                scene.last_full = None;
                scene.cached.clear();
                scene.routes.clear();
            }
            if settings.hide_hubs != profile.hide_hubs
                || settings.hide_sleeping != profile.hide_sleeping
                || settings.auto_coop != profile.auto_coop
            {
                last_refresh = None;
            }
            settings = profile;
            last_frame = None;
            atlas_scene.invalidate_settings();
        }
        let (radar_paused, _) = editor.radar_visibility();
        if tray_presentation != (settings.language, radar_paused) {
            tray_presentation = (settings.language, radar_paused);
            overlay.set_tray_presentation(settings.language, radar_paused);
        }
        connection.update(settings.auto_connect, now, |status| {
            editor.set_connection_status(status);
            #[cfg(feature = "diagnostics")]
            bug_reports::event("connection", serde_json::json!(format!("{status:?}")));
        });
        let attached = connection.game();
        let current_window = attached.map(|(window, _)| window);
        #[cfg(feature = "diagnostics")]
        let diagnostic_window = current_window.or_else(memory::game_window);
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
                && diagnostic_window.is_some_and(overlay::active)
                && !editor.capturing_hotkey();
            let report = bug_report && report_save.is_none() && !editor.report_open();
            if run_mark || report {
                let context = attached.and_then(|(window, game)| {
                    let session = game.session()?;
                    let area = game.area(session)?;
                    let player = game.position(session.render);
                    let bounds = overlay::game_bounds(window)?;
                    let view = game.map_view(session, bounds.width, bounds.height, &settings, None);
                    Some((session, json!({
                        "code": area.code, "name": area.name, "instance": session.hash, "hub": area.hub,
                        "client": game.diagnostic_client(),
                        "player": player.map(|p| [p.x, p.y, p.z]),
                        "view": view.map(map_ui::View::diagnostic),
                    })))
                });
                let radar = scene.as_ref().filter(|scene| {
                    context
                        .as_ref()
                        .is_some_and(|(session, _)| *session == scene.session)
                });
                let report_window = diagnostic_window;
                let bounds = report_window.and_then(overlay::visible_game_bounds);
                let state = json!({
                    "connection": format!("{:?}", editor.presentation().0),
                    "area": context.as_ref().map(|(_, area)| area),
                    "terrain_candidates": context.as_ref().and_then(|(session, _)| bug_reports::current_terrain(session.hash)),
                    "entity_scan": context.as_ref().and_then(|(session, _)| bug_reports::current_scan(session.hash)),
                    "bounds": bounds.map(|b| [b.x, b.y, b.width, b.height]),
                    "radar_paused": radar_paused,
                    "radar_frame_visible": last_frame.is_some(),
                    "radar": radar.map(|scene| json!({
                        "terrain": [scene.grid.width, scene.grid.height], "tiles_ready": scene.tiles_ready,
                        "points": bug_reports::points(&scene.points), "selected": scene.selected,
                        "routes": scene.routes.iter().take(12).map(|route| route.path.len()).collect::<Vec<_>>(),
                    })),
                    "atlas": context.and_then(|(session, _)| atlas_scene.diagnostics(session)),
                    "atlas_marks": atlas_frame.as_ref().map(|(_, frame): &(overlay::Bounds, atlas_revealer::Frame)| json!({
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
        if last_window != current_window {
            if last_window.is_some() {
                editor.game_lost();
            }
            last_window = current_window;
            #[cfg(feature = "diagnostics")]
            bug_reports::event("area", serde_json::Value::Null);
            scene = None;
            area = None;
            editor.set_radar_in_hub(false);
            area_session = None;
            remembered.clear();
            last_refresh = None;
            last_frame = None;
            last_view = None;
            atlas_scene.clear();
            editor.hideout_connection(current_window.is_some());
            atlas_world_seen = false;
            atlas_world_absent = None;
            atlas_frame = None;
            editor.set_ritual(None);
        }
        if edit {
            editor.show_standalone();
        }
        let ritual_focused = settings.atlas_revealer.enabled && editor.ritual_focused();
        if toggle_settings
            && let Some((window, _)) = attached
            && (overlay::active(window) || editor.focused_overlay() || ritual_focused)
            && let Some(bounds) = overlay::game_bounds(window)
        {
            editor.toggle_overlay(window, bounds);
        }
        let game_focused = current_window.is_some_and(overlay::active);
        editor.sync_visibility();
        let active = game_focused || editor.focused_overlay() || ritual_focused;
        #[cfg(feature = "diagnostics")]
        overlay.set_report_hotkey(
            diagnostic_window.is_some_and(overlay::active)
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
        let Some((window, game)) = attached else {
            overlay.hide();
            std::thread::sleep(Duration::from_millis(80));
            continue;
        };
        if !active {
            #[cfg(feature = "diagnostics")]
            if last_frame.is_some() || atlas_frame.is_some() {
                bug_reports::event("overlay_hidden", serde_json::json!("focus"));
            }
            overlay.hide();
            last_frame = None;
            atlas_frame = None;
            atlas_scene.invalidate_picture();
            if !check
                || !settings.atlas_revealer.enabled
                || radar_paused
                || overlay::visible_game_bounds(window).is_none()
            {
                std::thread::sleep(Duration::from_millis(80));
                continue;
            }
        }
        let atlas_session = settings
            .atlas_revealer
            .enabled
            .then(|| game.session())
            .flatten();
        if atlas_session.is_some() {
            atlas_world_seen = true;
            atlas_world_absent = None;
        } else if atlas_world_seen && game.world_unallocated() {
            let absent = *atlas_world_absent.get_or_insert(now);
            if now.duration_since(absent) >= Duration::from_millis(800) {
                editor.hideout_connection(true);
                atlas_world_seen = false;
                atlas_scene.clear();
            }
        } else {
            atlas_world_absent = None;
        }
        // Complete pending Atlas reads on focus loss without drawing or
        // continuously rescanning an unchanged background panel.
        if !active {
            if let Some(session) = atlas_session
                && atlas_scene
                    .refresh_snapshot(game, session, now, &editor, false)
                    .is_none()
            {
                editor.clear_live_hideouts();
            }
            std::thread::sleep(Duration::from_millis(80));
            continue;
        }
        let checked_session = atlas_session.or(area_session);
        if checked_session
            .is_some_and(|session| game.passive_tree_visible(session) && game.is_current(session))
        {
            #[cfg(feature = "diagnostics")]
            if last_frame.is_some() || atlas_frame.is_some() {
                bug_reports::event("overlay_hidden", serde_json::json!("passive_tree"));
            }
            overlay.hide();
            last_frame = None;
            atlas_frame = None;
            atlas_scene.invalidate_picture();
            editor.set_ritual(None);
            std::thread::sleep(Duration::from_millis(16).saturating_sub(now.elapsed()));
            continue;
        }

        if settings.atlas_revealer.enabled
            && let Some(bounds) = overlay::game_bounds(window)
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
            if let atlas_revealer::FrameUpdate::Draw(frame) = frame
                && atlas_frame
                    .as_ref()
                    .is_none_or(|(previous_bounds, previous)| {
                        *previous_bounds != bounds || previous != &frame
                    })
            {
                overlay.draw_atlas(bounds, &frame)?;
                atlas_frame = Some((bounds, frame));
            }
            editor.place_ritual(bounds);
            last_frame = None;
            std::thread::sleep(Duration::from_millis(16).saturating_sub(now.elapsed()));
            continue;
        }
        editor.clear_live_hideouts();
        atlas_scene.clear();
        if atlas_frame.take().is_some() {
            overlay.hide();
            editor.set_ritual(None);
        } else if settings.atlas_revealer.enabled {
            editor.set_ritual(None);
        }

        let refresh = last_refresh.is_none_or(|at| now - at >= Duration::from_millis(350));
        if refresh {
            let monitor = overlay::radar_monitor(window);
            if frame_monitor != Some(monitor) {
                frame_monitor = Some(monitor);
                frame_interval = overlay::radar_frame_interval(monitor);
                frame_deadline = None;
            }
            let session = game.session();
            if area_session != session || area.is_none() {
                if area_session != session {
                    last_view = None;
                }
                area = session.and_then(|session| game.area(session));
                area_session = session;
                #[cfg(feature = "diagnostics")]
                bug_reports::event(
                    "area",
                    serde_json::json!(area.as_ref().map(|area| serde_json::json!({
                        "code": area.code, "name": area.name, "hub": area.hub,
                        "instance": session.map(|session| session.hash),
                        "client": game.diagnostic_client(),
                    }))),
                );
                #[cfg(feature = "diagnostics")]
                if let Some(area) = &area
                    && area.hub
                    && settings.hide_hubs
                {
                    println!("Radar hidden in {} ({})", area.name, area.code);
                }
            }
            scene = match (session, &area, scene.take()) {
                (Some(session), Some(area), Some(existing))
                    if existing.session == session && !(area.hub && settings.hide_hubs) =>
                {
                    if !existing.tiles_ready
                        && let Some(tiles) = game.tile_data(session)
                        && tiles.len() == existing.grid.tile_count() * offsets::TILE_STRIDE
                        && let Some(updated) = Scene::read(game, session, area, &settings, &tiles)
                        && updated.tiles_ready
                    {
                        last_frame = None;
                        Some(updated)
                    } else {
                        Some(existing)
                    }
                }
                (Some(session), Some(area), _) if !(area.hub && settings.hide_hubs) => {
                    let tiles = game.tile_data(session).unwrap_or_default();
                    Scene::read(game, session, area, &settings, &tiles)
                }
                _ => None,
            };
            last_refresh = Some(now);
            editor.set_radar_in_hub(area.as_ref().is_some_and(|area| area.hub));
        }

        if radar_paused {
            #[cfg(feature = "diagnostics")]
            if last_frame.is_some() {
                bug_reports::event("overlay_hidden", serde_json::json!("paused"));
            }
            overlay.hide();
            last_frame = None;
            std::thread::sleep(Duration::from_millis(16));
            continue;
        }

        let frame = scene.as_mut().and_then(|scene| {
            let bounds = overlay::game_bounds(window)?;
            if !game.is_current(scene.session)
                || (checked_session != Some(scene.session)
                    && game.passive_tree_visible(scene.session))
            {
                return None;
            }
            let memory = area_memory(&mut remembered, scene.session.hash);
            let points_changed = scene.poll_points(game, &settings, memory, refresh);
            let player = game.position(scene.session.render)?;
            if !scene.grid.contains(player) {
                return None;
            }
            let previous_view = last_view
                .filter(|&(width, height, _)| (width, height) == (bounds.width, bounds.height))
                .map(|(_, _, view)| view);
            let view = game.map_view(
                scene.session,
                bounds.width,
                bounds.height,
                &settings,
                previous_view,
            )?;
            last_view = Some((bounds.width, bounds.height, view));
            let updated = scene.update_routes(player, memory, &settings, now);
            // Draw from the latest position after preparing routes for this frame.
            let player = game.position(scene.session.render)?;
            if !scene.grid.contains(player) {
                return None;
            }
            Some((
                bounds,
                Frame {
                    player: scene.coop.as_ref().map_or(player, |other| Position {
                        x: (player.x + other.position.x) / 2.0,
                        y: (player.y + other.position.y) / 2.0,
                        z: (player.z + other.position.z) / 2.0,
                    }),
                    view,
                    contour: &scene.contour,
                    points: &scene.points,
                    routes: if settings.show_routes {
                        &scene.routes
                    } else {
                        &[]
                    },
                    selected: scene.selected,
                    atlas: atlas.as_ref(),
                    settings: &settings,
                    reached_sockets: &memory.runestones,
                    reached: &memory.reached,
                },
                updated || points_changed,
                &scene.contour,
            ))
        });
        if let Some((bounds, frame, updated, contour)) = frame {
            let fingerprint = (bounds, frame.player, frame.view, frame.selected);
            if updated || last_frame != Some(fingerprint) {
                overlay.draw(bounds, frame, contour)?;
                last_frame = Some(fingerprint);
            }
        } else {
            overlay.hide();
            last_frame = None;
        }
        #[cfg(feature = "diagnostics")]
        if last_report_event.is_none_or(|last| now - last >= Duration::from_secs(1)) {
            last_report_event = Some(now);
            bug_reports::event(
                "radar",
                serde_json::json!({
                    "area": area.as_ref().map(|area| &area.code),
                    "instance": area_session.map(|session| session.hash),
                    "visible": last_frame.is_some(),
                    "view": last_frame.map(|(_, _, view, _)| view.diagnostic()),
                    "tiles_ready": scene.as_ref().is_some_and(|scene| scene.tiles_ready),
                    "terrain": scene.as_ref().map(|scene| [scene.grid.width, scene.grid.height]),
                    "targets": scene.as_ref().map(|scene| scene.points.iter()
                        .filter(|point| matches!(point.kind, Kind::Exit | Kind::Quest | Kind::Boss | Kind::Landmark))
                        .map(|point| (point.kind.style(), point.name.as_str()))
                        .collect::<std::collections::BTreeSet<_>>()),
                    "counts": scene.as_ref().map(|scene| bug_reports::point_counts(&scene.points)),
                }),
            );
        }
        if last_frame.is_some() {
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

fn load_atlas(settings: &Settings, config: &std::path::Path) -> Option<atlas::Atlas> {
    match settings.load_atlas(config) {
        Ok(atlas) => atlas,
        Err(_error) => {
            #[cfg(feature = "diagnostics")]
            eprintln!(
                "Icon atlas {}: {_error}. Using map markers.",
                settings.atlas_path(config).display()
            );
            None
        }
    }
}

struct Scene {
    session: Session,
    grid: Arc<Grid>,
    tiles_ready: bool,
    contour: Arc<[[Position; 2]]>,
    landmarks: Vec<Point>,
    points: Vec<Point>,
    doors: HashSet<[usize; 2]>,
    routes: Vec<Route>,
    selected: Option<usize>,
    coop: Option<Point>,
    point_scan: Option<mpsc::Receiver<Vec<Point>>>,
    scan_options: (bool, bool),
    motion_cursor: usize,
    job: Option<mpsc::Receiver<RouteBatch>>,
    search: RouteSearch,
    last_job: Option<Instant>,
    last_full: Option<Instant>,
    cached: HashMap<usize, (Position, Vec<[usize; 2]>)>,
}

const EXIT_LANDMARK_RADIUS: f32 = 100.0;

#[derive(Default)]
struct Remembered {
    reached: HashSet<usize>,
    runestones: HashSet<usize>,
    static_points: HashMap<usize, Point>,
}

fn area_memory(areas: &mut VecDeque<(u32, Remembered)>, hash: u32) -> &mut Remembered {
    const RECENT_AREAS: usize = 16;
    if areas.front().is_none_or(|(current, _)| *current != hash) {
        let memory = areas
            .iter()
            .position(|(key, _)| *key == hash)
            .and_then(|index| areas.remove(index))
            .map(|(_, memory)| memory)
            .unwrap_or_default();
        areas.push_front((hash, memory));
        areas.truncate(RECENT_AREAS);
    }
    &mut areas.front_mut().unwrap().1
}

struct RouteBatch {
    finished_search: Option<RouteSearch>,
    selected: Option<usize>,
    routes: Vec<Route>,
    cached: HashMap<usize, (Position, Vec<[usize; 2]>)>,
}

impl Scene {
    fn read(
        game: &Game,
        session: Session,
        area: &game::Area,
        settings: &Settings,
        tiles: &[u8],
    ) -> Option<Self> {
        let tiles = tiles.as_chunks::<{ offsets::TILE_STRIDE }>().0;
        let grid = game.terrain(session, tiles)?;
        let tiles_ready = tiles.len() == grid.tile_count();
        let player = game.position(session.render)?;
        if !grid.contains(player) {
            return None;
        }
        let contour = grid.contours().into();
        let code = &area.code;
        let landmarks = if tiles_ready {
            game.landmarks(
                &grid,
                code,
                tiles,
                #[cfg(feature = "diagnostics")]
                session,
            )
        } else {
            Vec::new()
        };
        let mut scene = Self {
            session,
            grid: Arc::new(grid),
            tiles_ready,
            contour,
            landmarks,
            points: Vec::new(),
            doors: HashSet::new(),
            routes: Vec::new(),
            selected: None,
            coop: None,
            point_scan: None,
            scan_options: (settings.hide_sleeping, settings.auto_coop),
            motion_cursor: 0,
            job: None,
            search: RouteSearch::default(),
            last_job: None,
            last_full: None,
            cached: HashMap::new(),
        };
        scene.set_points(
            game.points(session, &scene.grid, settings),
            settings,
            &mut Remembered::default(),
        );
        if !game.is_current(session) {
            return None;
        }
        #[cfg(feature = "diagnostics")]
        println!(
            "{} ({code}): {} x {} grid, {} POIs, cell elevations={}",
            area.name,
            scene.grid.width,
            scene.grid.height,
            scene.points.len(),
            !scene.grid.sub_heights.is_empty()
        );
        Some(scene)
    }

    fn poll_points(
        &mut self,
        game: &Arc<Game>,
        settings: &Settings,
        memory: &mut Remembered,
        refresh: bool,
    ) -> bool {
        let options = (settings.hide_sleeping, settings.auto_coop);
        let mut changed = false;
        if let Some(scan) = &self.point_scan {
            match scan.try_recv() {
                Ok(points) => {
                    self.point_scan = None;
                    if self.scan_options == options {
                        self.set_points(points, settings, memory);
                        changed = true;
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.point_scan = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if (refresh || self.scan_options != options) && self.point_scan.is_none() {
            let (send, receive) = mpsc::channel();
            self.point_scan = Some(receive);
            self.scan_options = options;
            let game = Arc::clone(game);
            let grid = Arc::clone(&self.grid);
            let settings = settings.clone();
            let session = self.session;
            std::thread::spawn(move || {
                let points = game.points(session, &grid, &settings);
                if game.is_current(session) {
                    let _ = send.send(points);
                }
            });
        }
        if let Some(companion) = &mut self.coop {
            changed |= game.refresh_position(companion, &self.grid);
        }
        let started = Instant::now();
        for i in 0..self.points.len() {
            if i % 16 == 0 && started.elapsed() >= Duration::from_millis(3) {
                break;
            }
            changed |= game.refresh_position(&mut self.points[self.motion_cursor], &self.grid);
            self.motion_cursor = (self.motion_cursor + 1) % self.points.len();
        }
        changed
    }

    fn set_points(&mut self, mut points: Vec<Point>, settings: &Settings, memory: &mut Remembered) {
        // A completed scan may contain older coordinates than the last rendered frame.
        let positions: HashMap<_, _> = self
            .points
            .iter()
            .chain(self.coop.iter())
            .filter_map(|point| point.motion_key().map(|key| (key, point.position)))
            .collect();
        for point in &mut points {
            if let Some(position) = point.motion_key().and_then(|key| positions.get(&key)) {
                point.position = *position;
            }
        }
        let previous_points = std::mem::replace(&mut self.points, points);
        let mut party = self.points.extract_if(.., |point| point.style == "coop");
        let candidate = party.next();
        self.coop = candidate.filter(|_| party.next().is_none());
        party.for_each(drop);
        for point in self.points.extract_if(.., |point| point.style == "used") {
            memory.static_points.remove(&point.id);
        }
        let doors = self
            .points
            .extract_if(.., |point| point.style == "open_door")
            .flat_map(|point| {
                let (x, y) = (point.position.x as usize, point.position.y as usize);
                (y.saturating_sub(1)..=(y + 1).min(self.grid.height - 1))
                    .flat_map(move |row| (x.saturating_sub(1)..=(x + 1)).map(move |col| [col, row]))
            })
            .filter(|&[x, _]| x < self.grid.width)
            .collect();
        if self.doors != doors {
            self.doors = doors;
            self.cached.clear();
            self.last_job = None;
        }
        if !settings.hide_sleeping {
            let mut seen = HashSet::new();
            for point in &self.points {
                seen.insert(point.id);
                if matches!(
                    point.style.as_str(),
                    "supplies_chest"
                        | "abyss_crack"
                        | "abyss_pit"
                        | "research_strongbox"
                        | "armourer_strongbox"
                ) {
                    memory.static_points.insert(point.id, point.clone());
                }
            }
            self.points.extend(
                memory
                    .static_points
                    .values()
                    .filter(|point| !seen.contains(&point.id))
                    .cloned(),
            );
        }
        for landmark in &self.landmarks {
            if let Some(point) = self
                .points
                .iter_mut()
                .filter(|point| {
                    (point.kind == landmark.kind
                        || matches!((point.kind, landmark.kind), (Kind::Exit, Kind::Landmark)))
                        && (landmark.kind != Kind::Landmark || landmark.style == point.style)
                        && if landmark.name == "Corpse-snake Venom" {
                            point.name == landmark.name
                        } else {
                            distance(point.position, landmark.position)
                                < if landmark.kind == Kind::Exit {
                                    EXIT_LANDMARK_RADIUS
                                } else {
                                    45.0
                                }
                        }
                })
                .min_by(|a, b| {
                    distance(a.position, landmark.position)
                        .total_cmp(&distance(b.position, landmark.position))
                })
            {
                if matches!(landmark.kind, Kind::Exit | Kind::Quest | Kind::BossArena) {
                    point.name.clone_from(&landmark.name);
                }
            } else {
                self.points
                    .push(remembered_exit(landmark, &previous_points).clone());
            }
        }
        self.points
            .sort_by_key(|point| (std::cmp::Reverse(point.kind), point.id));
        self.motion_cursor %= self.points.len().max(1);
    }

    fn select(&mut self, player: Position, settings: &Settings, reached: &HashSet<usize>) -> bool {
        let candidates = self
            .points
            .iter()
            .filter(|point| route_candidate(point, settings, reached));
        if candidates
            .clone()
            .any(|point| Some(point.id) == self.selected)
        {
            return false;
        }
        let rank = |point: &Point| {
            let range = distance(player, point.position);
            let objective = matches!(point.kind, Kind::Quest | Kind::Boss) && range < 100.0;
            (!objective, range)
        };
        let next = candidates
            .clone()
            .filter(|point| distance(player, point.position) >= 6.0)
            .min_by(|a, b| {
                let (a_kind, a_range) = rank(a);
                let (b_kind, b_range) = rank(b);
                a_kind
                    .cmp(&b_kind)
                    .then_with(|| a_range.total_cmp(&b_range))
            })
            .or_else(|| candidates.into_iter().next())
            .map(|point| point.id);
        let changed = self.selected != next;
        self.selected = next;
        changed
    }

    fn update_routes(
        &mut self,
        player: Position,
        memory: &mut Remembered,
        settings: &Settings,
        now: Instant,
    ) -> bool {
        let mut updated = false;
        if !settings.show_routes {
            self.job = None;
            self.cached.clear();
            updated = !self.routes.is_empty();
            self.routes.clear();
        }
        if let Some(job) = &self.job {
            match job.try_recv() {
                Ok(batch) => {
                    let complete = batch.finished_search.is_some();
                    if let Some(search) = batch.finished_search {
                        self.search = search;
                        self.job = None;
                    }
                    if batch.selected == self.selected && self.last_job.is_some() {
                        if complete {
                            updated = self.routes != batch.routes;
                            self.cached = batch.cached;
                            self.routes = batch.routes;
                        } else if let Some(route) = batch.routes.into_iter().next() {
                            self.routes.retain(|old| old.id != route.id);
                            self.routes.push(route);
                            updated = true;
                        }
                    }
                    if !complete {
                        return updated;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => self.job = None,
            }
        }
        let options = &settings.routes;
        if self.last_job.is_some_and(|time| {
            now - time < Duration::from_millis(options.interval_ms.clamp(5, 1000))
        }) {
            return updated;
        }
        self.last_job = Some(now);
        let full = self.last_full.is_none_or(|time| {
            now - time >= Duration::from_millis(options.full_interval_ms.clamp(1000, 10000))
        });
        if full {
            self.last_full = Some(now);
        }
        let range = f32::from(options.reached_distance.clamp(1, 500));
        for point in &self.points {
            if distance(player, point.position) < range {
                if options.hide_sockets_near && point.sockets.is_some() {
                    memory.runestones.insert(point.id);
                }
                if options.hide_reached {
                    memory.reached.insert(point.id);
                }
            }
        }
        if self.select(player, settings, &memory.reached) {
            self.routes.clear();
            updated = true;
        }
        if !settings.show_routes {
            return updated;
        }
        let selected = self.selected;
        let mut targets: Vec<_> = self
            .points
            .iter()
            .filter_map(|point| {
                let style = route_style(point, settings, &memory.reached)?;
                let chosen = options.selected && selected == Some(point.id);
                let automatic = options.multiple;
                (chosen || automatic).then_some((
                    point.id,
                    point.position,
                    if chosen { [255, 204, 92] } else { style.color },
                    chosen,
                ))
            })
            .collect();
        targets.sort_by(|a, b| {
            b.3.cmp(&a.3)
                .then_with(|| distance(player, a.1).total_cmp(&distance(player, b.1)))
        });
        // shortcut: cap concurrent paths for large maps, expose a target limit if needed.
        targets.truncate(12);
        if targets.is_empty() {
            updated |= !self.routes.is_empty();
            self.routes.clear();
            self.cached.clear();
            return updated;
        }
        let grid = Arc::clone(&self.grid);
        let doors = self.doors.clone();
        let cached = if full {
            HashMap::new()
        } else {
            std::mem::take(&mut self.cached)
        };
        let mut search = std::mem::take(&mut self.search);
        let options = options.clone();
        let budget = Duration::from_millis(options.interval_ms.clamp(80, 160));
        let (sender, job) = mpsc::channel();
        self.job = Some(job);
        std::thread::spawn(move || {
            let mut batch = RouteBatch {
                finished_search: None,
                selected,
                routes: Vec::new(),
                cached: HashMap::new(),
            };
            let count = targets.len();
            for (id, target, color, chosen) in targets {
                let share = if count == 1 {
                    budget
                } else if chosen {
                    budget / 2
                } else if options.selected && selected.is_some() {
                    budget / 2 / (count as u32 - 1)
                } else {
                    budget / count as u32
                };
                search.deadline = Some(Instant::now() + share);
                let reuse = options.reuse_segments.clamp(0, 20);
                let mut path = Vec::new();
                let mut path_target = target;
                if reuse > 0
                    && let Some((old, previous)) = cached.get(&id)
                    && distance(*old, target) < 4.0
                    && previous.len() > reuse + 1
                {
                    let join = navigation::rejoin_index(previous, player, reuse);
                    path = grid.route(
                        player,
                        grid.at(previous[join]),
                        &doors,
                        options.smooth,
                        &mut search,
                    );
                    if path.last() == Some(&previous[join]) {
                        path.extend_from_slice(&previous[join + 1..]);
                        path_target = *old;
                    } else {
                        path.clear();
                    }
                }
                if path.is_empty() {
                    path = grid.route(player, target, &doors, options.smooth, &mut search);
                }
                let route = Route {
                    id,
                    path: grid.route_positions(&path),
                    color,
                };
                if chosen {
                    batch.routes.push(route);
                } else {
                    batch.routes.insert(0, route);
                }
                if !search.limited {
                    batch.cached.insert(id, (path_target, path));
                }
                if chosen
                    && count > 1
                    && sender
                        .send(RouteBatch {
                            finished_search: None,
                            selected,
                            routes: batch.routes.clone(),
                            cached: HashMap::new(),
                        })
                        .is_err()
                {
                    return;
                }
            }
            batch.finished_search = Some(search);
            let _ = sender.send(batch);
        });
        updated
    }
}

fn remembered_exit<'a>(landmark: &'a Point, previous: &'a [Point]) -> &'a Point {
    if landmark.kind != Kind::Exit {
        return landmark;
    }
    previous
        .iter()
        .filter(|point| {
            point.kind == Kind::Exit
                && !point.is_terrain_derived()
                && point.id != landmark.id
                && point.name == landmark.name
                && distance(point.position, landmark.position) < EXIT_LANDMARK_RADIUS
        })
        .min_by(|a, b| {
            distance(a.position, landmark.position)
                .total_cmp(&distance(b.position, landmark.position))
        })
        .unwrap_or(landmark)
}

fn route_style(
    point: &Point,
    settings: &Settings,
    reached: &HashSet<usize>,
) -> Option<settings::Style> {
    let style = settings.style(&point.style);
    (style.path
        && style.show
        && style.size > 0
        && !(settings.routes.hide_reached && reached.contains(&point.id)))
    .then_some(style)
}

fn route_candidate(point: &Point, settings: &Settings, reached: &HashSet<usize>) -> bool {
    route_style(point, settings, reached).is_some()
}

fn distance(a: Position, b: Position) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_exit_keeps_the_last_entity_position_when_it_unloads() {
        let point = |id, x, name: &str| {
            let mut point = Point::fixture(id, Position { x, y: 0.0, z: 0.0 }, Kind::Exit);
            point.name = name.to_owned();
            point
        };
        let landmark = point(1 << 31, 150.0, "Cemetery of the Eternals");
        let resolved = point(10, 124.0, &landmark.name);
        let unrelated = point(11, 144.0, "Forgotten Riches");
        let distant = point(12, 300.0, &landmark.name);
        let other_tile = point((1 << 31) + 1, 142.0, &landmark.name);
        let previous = [unrelated, distant, other_tile, resolved];
        let pinned = remembered_exit(&landmark, &previous);
        assert_eq!(pinned.id, 10);
        assert_eq!(pinned.position.x, 124.0);
        assert_eq!(remembered_exit(&landmark, &[]).id, landmark.id);
    }

    #[test]
    fn routes_follow_visibility_and_independent_display_options() {
        let mut settings = Settings::default();
        settings.routes.selected = true;
        for key in ["quest", "boss", "exit"] {
            settings.styles.get_mut(key).unwrap().path = true;
        }
        let position = |x| Position { x, y: 0.0, z: 0.0 };
        let mut scene = Scene {
            session: Session {
                state: 0,
                area: 0,
                hash: 0,
                render: 0,
            },
            grid: Arc::new(Grid {
                width: 120,
                height: 1,
                walkable: vec![1; 120],
                tile_heights: vec![],
                sub_heights: vec![],
            }),
            tiles_ready: true,
            contour: Arc::from([]),
            landmarks: vec![],
            points: vec![
                Point::fixture(1, position(20.0), Kind::Quest),
                Point::fixture(2, position(70.0), Kind::Boss),
                Point::fixture(3, position(100.0), Kind::Exit),
            ],
            doors: HashSet::new(),
            routes: vec![],
            selected: Some(1),
            coop: None,
            point_scan: None,
            scan_options: (false, true),
            motion_cursor: 0,
            job: None,
            search: RouteSearch::default(),
            last_job: None,
            last_full: None,
            cached: HashMap::new(),
        };
        let now = Instant::now();
        let mut memory = Remembered::default();
        scene.update_routes(position(0.0), &mut memory, &settings, now);
        assert!(memory.reached.contains(&1));
        assert_eq!(scene.selected, Some(2));
        let batch = scene
            .job
            .take()
            .unwrap()
            .recv_timeout(Duration::from_secs(1))
            .unwrap();
        assert_eq!(batch.routes[0].path.last().unwrap().x, 70.0);

        let player = position(0.0);
        scene.update_routes(
            player,
            &mut memory,
            &settings,
            now + Duration::from_millis(79),
        );
        assert!(scene.job.is_none());
        scene.update_routes(
            player,
            &mut memory,
            &settings,
            now + Duration::from_millis(80),
        );
        scene
            .job
            .take()
            .unwrap()
            .recv_timeout(Duration::from_secs(1))
            .unwrap();

        settings.styles.get_mut("boss").unwrap().show = false;
        scene.update_routes(
            position(0.0),
            &mut memory,
            &settings,
            now + Duration::from_secs(1),
        );
        assert_eq!(scene.selected, Some(3));
        let batch = scene
            .job
            .take()
            .unwrap()
            .recv_timeout(Duration::from_secs(1))
            .unwrap();
        assert_eq!(batch.routes[0].path.last().unwrap().x, 100.0);

        settings.styles.get_mut("boss").unwrap().show = true;
        scene.selected = None;
        for (seconds, selected, multiple, endpoints) in [
            (2, true, false, &[70.0][..]),
            (3, false, true, &[100.0, 70.0][..]),
            (4, true, true, &[100.0, 70.0][..]),
        ] {
            settings.routes.selected = selected;
            settings.routes.multiple = multiple;
            scene.update_routes(
                position(0.0),
                &mut memory,
                &settings,
                now + Duration::from_secs(seconds),
            );
            let job = scene.job.take().unwrap();
            let mut batch = job.recv_timeout(Duration::from_secs(1)).unwrap();
            if selected && multiple {
                assert!(batch.finished_search.is_none());
                assert_eq!(batch.routes.len(), 1);
                assert_eq!(batch.routes[0].id, 2);
                batch = job.recv_timeout(Duration::from_secs(1)).unwrap();
            }
            scene.search = batch.finished_search.unwrap();
            let actual: Vec<_> = batch
                .routes
                .iter()
                .map(|route| route.path.last().unwrap().x)
                .collect();
            assert_eq!(actual, endpoints);
            let boss = batch.routes.last().unwrap();
            let color = if selected {
                [255, 204, 92]
            } else {
                settings.style("boss").color
            };
            assert_eq!(boss.color, color);
            scene.routes = batch.routes;
        }
        assert!(!scene.routes.is_empty());
        settings.routes.selected = false;
        settings.routes.multiple = false;
        scene.update_routes(
            position(0.0),
            &mut memory,
            &settings,
            now + Duration::from_secs(5),
        );
        assert!(scene.job.is_none());
        assert!(scene.routes.is_empty());

        settings.show_routes = false;
        settings.routes.multiple = true;
        settings.routes.hide_reached = true;
        settings.routes.reached_distance = 1;
        let target = scene.points.last().unwrap();
        let (target_position, id) = (target.position, target.id);
        assert!(!memory.reached.contains(&id));
        scene.update_routes(
            target_position,
            &mut memory,
            &settings,
            now + Duration::from_secs(6),
        );
        assert!(memory.reached.contains(&id));
        assert!(scene.job.is_none());

        settings.show_routes = true;
        settings.routes.selected = true;
        settings.routes.multiple = false;
        settings.routes.hide_reached = false;
        scene.points = vec![Point::fixture(2, position(73.0), Kind::Boss)];
        scene.selected = Some(2);
        scene.last_job = None;
        scene.last_full = Some(now + Duration::from_secs(7));
        scene.cached = HashMap::from([(
            2,
            (
                position(70.0),
                vec![[0, 0], [10, 0], [20, 0], [30, 0], [40, 0], [50, 0], [70, 0]],
            ),
        )]);
        for (elapsed_ms, target, endpoint) in [(7000, 73.0, 70.0), (7100, 76.0, 76.0)] {
            scene.points[0].position = position(target);
            scene.update_routes(
                player,
                &mut memory,
                &settings,
                now + Duration::from_millis(elapsed_ms),
            );
            let batch = scene
                .job
                .take()
                .unwrap()
                .recv_timeout(Duration::from_secs(1))
                .unwrap();
            assert_eq!(batch.routes[0].path.last().unwrap().x, endpoint);
            assert_eq!(batch.cached[&2].0.x, endpoint);
            scene.cached = batch.cached;
        }
    }

    #[test]
    fn remembered_areas_keep_recent_visits_and_evict_the_oldest() {
        let mut areas = VecDeque::new();
        for hash in 0..16 {
            area_memory(&mut areas, hash).reached.insert(hash as usize);
        }
        assert!(area_memory(&mut areas, 0).reached.contains(&0));
        area_memory(&mut areas, 16);
        assert_eq!(areas.len(), 16);
        assert!(area_memory(&mut areas, 1).reached.is_empty());
    }
}
#[test]
fn route_candidates_require_an_explicit_path_flag_even_for_tiles_and_bosses() {
    let mut settings = Settings::default();
    let position = Position {
        x: 1.0,
        y: 1.0,
        z: 0.0,
    };
    let tile = Point::fixture(1 << 31, position, Kind::Quest);
    let boss = Point::fixture(2, position, Kind::Boss);
    for point in [tile, boss] {
        settings.styles.get_mut(&point.style).unwrap().path = false;
        assert!(!route_candidate(&point, &settings, &HashSet::new()));
        settings.styles.get_mut(&point.style).unwrap().path = true;
        assert!(route_candidate(&point, &settings, &HashSet::new()));
        assert!(!route_candidate(
            &point,
            &settings,
            &HashSet::from([point.id])
        ));
        settings.styles.get_mut(&point.style).unwrap().show = false;
        assert!(!route_candidate(&point, &settings, &HashSet::new()));
    }
}
