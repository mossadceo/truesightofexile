#![windows_subsystem = "windows"]

mod app;
mod atlas_revealer;
mod branding;
#[cfg(feature = "diagnostics")]
mod bug_reports;
mod connection;
mod display;
mod expedition;
mod game;
mod icons;
mod map_ui;
mod memory;
mod navigation;
mod offsets;
mod overlay;
mod platform;
mod poi;
mod profiles;
mod radar;
mod radar_encounters;
mod resources;
mod route_presets;
mod settings;
mod settings_window;
mod shell;
mod tracker;

pub(crate) static GEOLOGICA: &[u8] = include_bytes!("../data/Geologica.ttf");

#[cfg(test)]
fn test_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/diagnostics");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(feature = "diagnostics")]
use game::Game;
#[cfg(feature = "diagnostics")]
use settings::Settings;
use std::path::PathBuf;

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
        let Some(instance) = shell::Instance::start(&config)? else {
            return Ok(());
        };
        Some(instance)
    };
    platform::set_dpi_awareness();
    #[cfg(feature = "diagnostics")]
    if _diagnostic {
        let settings = Settings::read(&config)?;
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
        let world = game.world().ok_or("World unavailable")?;
        if atlas_probe {
            return atlas_revealer::probe(&game, world, bounds, &settings, capture);
        }
        let session = game
            .player_session(world)
            .ok_or("No supported in-game state found")?;
        return radar::probe(&game, session, bounds, &settings, dump_tiles);
    }

    settings_window::launch(profiles::Store::open(config)?)?;
    Ok(())
}
