# TrueSight Of Exile

TrueSight Of Exile is a Windows x64 radar overlay for Path of Exile 2. It displays a map over the game, marks recognized objects, and draws routes to selected targets. The settings window is available in English and Russian.

## Download and run

1. Download the Windows ZIP from the [latest release](https://github.com/mossadceo/truesightofexile/releases/latest).
2. Extract it to a writable folder and run `tsoe.exe`. For older releases, run the executable included in the archive.
3. While the radar is active, press `F10` in game to open settings. You can change the hotkey in the window header.

The executable includes the default icon atlas and settings. TrueSight Of Exile reads memory from the Path of Exile 2 client. Game patches may require a TrueSight Of Exile update to restore map and object detection.

## Features

- Visibility controls for the map and individual objects.
- Overlay position and scale calibration.
- Built-in icon atlas and support for custom icons.
- Route presets with JSON import and export.
- Native settings window built with GPUI Kit and system tray controls.
- Atlas Revealer labels endgame Atlas nodes, searches their content, and draws routes from accessible maps.
- Expedition shows estimated stack prices beside Runeshape rewards and includes a searchable recipe list.

## Report a bug

Open an issue in [GitHub Issues](https://github.com/mossadceo/truesightofexile/issues). Include your TrueSight Of Exile and PoE2 versions and steps to reproduce the problem.

## Build and run

Install Rust 1.95 or newer, Visual Studio Build Tools with the C++ components, and a Windows SDK that includes `fxc.exe`. If the SDK is installed in a nonstandard location, set `GPUI_FXC_PATH` to the full path to `fxc.exe`.

```powershell
rustup toolchain install stable-x86_64-pc-windows-msvc
.\build.ps1 -Configuration Release
.\dist\tsoe.exe
.\build.ps1 -Configuration Dev
.\dist\dev\tsoe.exe
```

Release is the default for `.\build.ps1`. It builds with optimizations and strips debug symbols. DEV enables diagnostics and keeps source line information for the application in Cargo's `target/` directory. DEV dependencies are built without debug information to reduce cache size. Both use the same Radar and Atlas Revealer code. Quit from the tray before replacing a running executable, and run only one copy at a time.

The large map moves cached terrain contours in a separate window. Radar switches to the combined renderer if the layered windows cannot be updated. To force the combined renderer for one launch, set `$env:TSOE_LEGACY_RADAR = '1'` in PowerShell before starting TrueSight.

Both builds verify bundled assets at startup. When intentionally editing a bundled asset, update its SHA-256 in `src/resources.rs` and run the resource tests. Hash text assets with LF line endings and binary assets as-is.

Keep temporary captures and QA output under `target/diagnostics/`. After testing, reclaim disk space by removing `target/debug/`, `target/release/`, and `target/x86_64-pc-windows-msvc/`. Keep `target/diagnostics/` if it holds profiles or tools you still need, and keep the SDK and compiler outside the repository.

## Settings

TrueSight Of Exile stores `radar.json` alongside the executable, so Release and DEV have separate defaults. Release continues to use the existing `dist/radar.json` after the executable rename. To use an existing profile in the repository root, run `.\dist\tsoe.exe --config .\radar.json`. The first launch uses built-in defaults and the built-in icon atlas when there is no profile. To use a custom atlas, place `radar-icons.png` next to the profile or executable.

The **Routes** tab lets you switch between built-in and personal presets. A personal preset stores which routes are enabled and how their paths are drawn. You can export personal presets to JSON and import them from a file. Each import adds a separate preset.

When the radar is active, `F10` opens settings over the game. To change the hotkey, click the current key in the window header. Closing the window hides it. Launching the executable again with the same profile shows the window. To open a different profile, quit TrueSight Of Exile from the tray first.

If the profile changes on disk, the editor retains its changes until you resolve the conflict. **Reload settings** applies the version on disk and saves unsaved edits to a separate copy. The `rules` and `landmarks` fields are retained for profile compatibility. The radar uses built-in rules and landmarks.

### Expedition

Open **Expedition → Reward prices** and enable **Load reward prices**. Choose the league and the game client's language. **Current** follows the first challenge league on [poe.ninja](https://poe.ninja/docs/api). **HC** selects the temporary hardcore league. The catalog works offline and searches English and Russian reward names and runes.

With **Show prices in game** enabled, connect to PoE2 and open Runeshape Combinations. While the game is focused, TrueSight uses Windows OCR locally to read visible rows. The prices replace the radar while the list is visible. Gold marks the highest priced recognized stack. Values below one Divine Orb are shown in Exalted Orbs. A dash means no exact exchange quote exists, for example for a random unique. A missing label means the row could not be recognized. Check the game language and Windows OCR language pack if rows are missing.

Only league and price requests go to poe.ninja. Frames and recognized text stay in memory. Quotes refresh hourly, with another attempt after five minutes on failure. The [Runeshape catalog](https://poe2db.tw/Runeshape_Combinations) is bundled separately from live prices. To refresh it, save the English and Russian pages under `target/diagnostics/`, run `node tools/generate-runeshapes.cjs <english.html> <russian.html>` and update the resource digest.

### Atlas Revealer

Enable **Atlas Revealer** under **Atlas settings**, then open the **Endgame** tab in the game's world map. Type comma-separated terms to search map names and contents. In **Map categories**, enable routing, set the hop limit, and reorder categories to change which one supplies a map's label and route colors.

Manual searches also match map IDs with category routing switched off. When every match is off screen, a guide points toward a result and shows its grid coordinates and the match count. If no current map matches, a **Remembered** guide can point to a match previously seen in the same area session. It uses saved grid coordinates and does not invent routes through unloaded maps. Panning into empty fog does not guarantee that the client will supply more maps.

The **Biome filter** works independently of border colors. **Cities** clears the text search and selects Ezomyte, Faridun and Vaal. It filters by biome and does not verify usable tablet slots. Enabled route categories also show their targets outside the selected biomes. The search guide counts only matches in the selected biomes. Clear all biome switches to remove the filter.

For an opt-in DEV performance trace, set `TSOE_ATLAS_PERF=1` when launching from PowerShell and capture stderr. The trace reports calls and requested bytes for snapshot and camera reads, plus timing for tree building, route preparation, mark generation, rasterization, and window presentation. Quit from the tray to emit remaining samples.

In **Ritual**, enable Rite predictions and edit reward weights. **Head of the King** opens when Ritual line mode is active. Select one or more chains there to highlight them on the Atlas.

## PoE2 diagnostics

DEV starts a new local journal in `target/diagnostics/radar-runs/` for each run. It records zone transitions, connection status, and changes in radar state and detected targets. With the game focused, press **F9** to add a scene snapshot without opening a form. A Windows notification sound confirms the mark was written. A separate error sound indicates a write failure. DEV also attempts a screenshot beside the journal. **F9** is reserved for marking in DEV.

In DEV, press **Ctrl+Shift+F9** while the game is focused or choose **Report a problem** from the tray menu. The capture is saved before the description window opens. Add what happened and what you expected, then return to the game. Closing the window keeps the capture.

Reports are stored locally in `dist/dev/bug-reports/`, one folder per report. Each contains the effective settings, a Radar and Atlas state snapshot, and up to two minutes of recent diagnostic events in memory. The screenshot captures the game window directly and adds the TrueSight overlay when it is visible over the same client area. Images are limited to 1366 × 768. If capture is unavailable, the report records the error. The directory holds up to 32 captures. Move or remove old report folders to free space. Reports and their descriptions stay on disk until you move or remove them.

Both builds use the current game layout and locate game state using a client signature. If they cannot locate game state, they stay disconnected and retry. The executable hash is available in DEV diagnostics.

Run the following DEV commands in PowerShell. `--client-build` prints the running client's SHA-256 without reading game state. After a patch, use a local DEV build to verify that the signature and offsets still work for Radar and Atlas Revealer. Load a character into an area outside town for the Radar probes.

```powershell
.\dist\dev\tsoe.exe --client-build | Out-Host
.\dist\dev\tsoe.exe --probe --config .\radar.json | Out-Host
.\dist\dev\tsoe.exe --tiles --config .\radar.json | Out-Host
.\dist\dev\tsoe.exe --default-config | Out-Host
```

The `--probe` option reports the area, player coordinates, map state, detected objects, and path vertex counts. The `--tiles` option also lists tile paths for checking landmarks. If the radar stops recognizing game state or areas after a patch, start with `src/offsets.rs` and the game state reads in `src/game.rs`. For incorrect landmark detection, check `data/terrain-anchors.tsv` and `data/landmarks.tsv`.

For a repeatable comparison, run `./dist/dev/tsoe.exe --atlas-capture | Out-Host` from the repository root with the Atlas open. The DEV command saves all loaded nodes and connections under `target/diagnostics/` without process addresses. Run `./dist/dev/tsoe.exe --atlas-replay <snapshot.json> --config <profile.json> | Out-Host` to check bounds and filters offline. Replay does not render the overlay or access the game.

With the Endgame Atlas open, run `.\dist\dev\tsoe.exe --atlas-probe --config .\target\diagnostics\radar.json | Out-Host` to inspect Atlas nodes, connections and Ritual line state after a game patch. Launch DEV from PowerShell to see connection outcomes, profile or icon-atlas errors, and Radar scene summaries while the app runs.

Run the tests and check formatting.

```powershell
cargo +stable-x86_64-pc-windows-msvc test --locked --features diagnostics --target x86_64-pc-windows-msvc --target-dir target
cargo +stable-x86_64-pc-windows-msvc test --locked --release --target x86_64-pc-windows-msvc --target-dir target
cargo fmt --check
```

To test the settings window without the game, use a separate profile under `target/diagnostics/` with `"auto_connect": false`. Keep temporary diagnostics, screenshots, and test artifacts in that directory.

## Third-party materials

See the [third-party license notices](THIRD_PARTY_LICENSES.txt).

Atlas Revealer follows the behavior of GameHelper2 Atlas2 v2.9.0. The Rust implementation uses original overlay glyphs and references the game layouts documented in the two upstream projects. [Atlas2 v2.9.0](https://github.com/Gordin/GameHelper2/releases/tag/v2.9.0) · [GameHelper2](https://github.com/Gordin/GameHelper2) · [yokkenUA/Atlas](https://github.com/yokkenUA/Atlas)
