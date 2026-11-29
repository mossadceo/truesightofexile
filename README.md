# Truuesight

Truuesight is a Windows x64 radar overlay for Path of Exile 2. It displays a map over the game, marks recognized objects, and draws routes to selected targets. The settings window is available in English and Russian.

## Download and run

1. Download `Truuesight.exe` from the [latest release](https://github.com/mossadceo/Truuesight/releases/latest).
2. Put the executable in a folder where it can save settings, then run it.
3. While the radar is active, press `F10` in game to open settings. You can change the hotkey in the window header.

The executable includes the default icon atlas and settings. Truuesight reads memory from the Path of Exile 2 client. Game patches may require a Truuesight update to restore map and object detection.

## Features

- Visibility controls for the map and individual objects.
- Overlay position and scale calibration.
- Built-in icon atlas and support for custom icons.
- Route presets with JSON import and export.
- Native settings window built with GPUI Kit and system tray controls.

## Report a bug

Open an issue in [GitHub Issues](https://github.com/mossadceo/Truuesight/issues). Include your Truuesight and PoE2 versions and steps to reproduce the problem.

## Build and run

Install Rust 1.95 or newer, Visual Studio Build Tools with the C++ components, and a Windows SDK that includes `fxc.exe`. If the SDK is installed in a nonstandard location, set `GPUI_FXC_PATH` to the full path to `fxc.exe`.

```powershell
rustup toolchain install stable-x86_64-pc-windows-msvc
.\build.ps1
.\dist\Truuesight.exe
```

Run `.\build.ps1` after each completed change. The script builds the release in `target/` and copies the executable to `dist/Truuesight.exe`. Run the application from `dist/`. If it is already running, quit from the system tray before building so Windows can replace the executable.

## Settings

Truuesight stores `radar.json` alongside the executable. To use an existing profile in the repository root, run `.\dist\Truuesight.exe --config .\radar.json`. The first launch uses built-in defaults and the built-in icon atlas when there is no profile. To use a custom atlas, place `radar-icons.png` next to the profile or executable.

The **Routes** tab lets you switch between built-in and personal presets. A personal preset stores which routes are enabled and how their paths are drawn. You can export personal presets to JSON and import them from a file. Each import adds a separate preset.

When the radar is active, `F10` opens settings over the game. To change the hotkey, click the current key in the window header. Closing the window hides it. Launching the executable again with the same profile shows the window. To open a different profile, quit Truuesight from the tray first.

If the profile changes on disk, the editor retains its changes until you resolve the conflict. **Reload settings** applies the version on disk and saves unsaved edits to a separate copy. The `rules` and `landmarks` fields are retained for profile compatibility. The radar uses built-in rules and landmarks.

## PoE2 diagnostics

To check Truuesight after a game patch, load a character into an area outside town and run the diagnostic commands in PowerShell. The application prints the results and exits.

```powershell
.\dist\Truuesight.exe --probe --config .\radar.json | Out-Host
.\dist\Truuesight.exe --tiles --config .\radar.json | Out-Host
.\dist\Truuesight.exe --default-config | Out-Host
```

The `--probe` option reports the area, player coordinates, map state, detected objects, and path vertex counts. The `--tiles` option also lists tile paths for checking landmarks. If the radar stops recognizing game state or areas after a patch, start with `src/offsets.rs` and the game state reads in `src/game.rs`. For incorrect landmark detection, check `data/terrain-anchors.tsv` and `data/landmarks.tsv`.

Run the tests and check formatting.

```powershell
cargo +stable-x86_64-pc-windows-msvc test --locked --target x86_64-pc-windows-msvc --target-dir target
cargo fmt --check
```

To test the settings window without the game, use a separate profile under `target/diagnostics/` with `"auto_connect": false`. Keep temporary diagnostics, screenshots, and test artifacts in that directory.

## Third-party materials

See the [third-party license notices](THIRD_PARTY_LICENSES.txt).
