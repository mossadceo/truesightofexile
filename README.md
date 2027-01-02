# TrueSight Of Exile

TrueSight Of Exile is a Windows x64 radar overlay for Path of Exile 2. It displays a map over the game, marks recognized objects, and draws routes to selected targets. The settings window is available in English and Russian.

For developers, the [2.0 architecture guide](ARCHITECTURE.md) covers the frame loop, background jobs, profile compatibility and regression checks.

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
- Hiveblood and Gold balances below the settings window title bar.
- Atlas Revealer labels endgame Atlas nodes, searches their content, and draws routes from accessible maps.
- Expedition shows estimated stack prices beside Runeshape rewards and includes a searchable recipe list.

## Report a bug

Open an issue in [GitHub Issues](https://github.com/mossadceo/truesightofexile/issues). Include your TrueSight Of Exile and PoE2 versions and steps to reproduce the problem.

## Build and run

Install Rust 1.95 or newer, Visual Studio Build Tools with the C++ components, and a Windows SDK that includes `fxc.exe`. If the SDK is installed in a nonstandard location, set `GPUI_FXC_PATH` to the full path to `fxc.exe`.

```powershell
rustup toolchain install stable-x86_64-pc-windows-msvc --component rustfmt --component clippy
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

To see distant Breaches, enable the **Breach** icon and turn off **Hide objects outside network range**. On the large map, **Breach?** marks a likely location inferred from terrain. Radar shows these previews only when the number of possible sites agrees with the map's Breach count. A loaded portal replaces its preview. On ambiguous layouts, Radar waits for the game to reveal the individual portals.

When the radar is active, `F10` opens settings over the game. To change the hotkey, click the current key in the window header. Closing the window hides it. Launching the executable again with the same profile shows the window. To open a different profile, quit TrueSight Of Exile from the tray first.

A clean profile follows external edits automatically. If you have unsaved edits, the editor keeps them until you resolve the conflict. **Reload settings** applies the version on disk and saves unsaved edits to a separate copy. The `rules` and `landmarks` fields are retained for profile compatibility. The radar uses built-in rules and landmarks.

Version 2.0 keeps existing JSON files and fresh profiles unversioned for compatibility with 1.x. Older defaults and migrations still apply, including the historical conversion of a 250 ms route interval to 80 ms. To preserve an explicit 250 ms interval or custom values that exactly match old factory weights, add `"schema_version": 2` at the top level of a current profile. Keep an unversioned copy if you need to open the profile in 1.x. Unsupported versions are rejected.

### Resource tracker

The strip under the title bar shows Hiveblood against its 100,000 cap and your Gold balance. Click the gear on the right to hide or show either counter. The same strip is available in the standalone window and in the in-game settings opened with `F10`.

PoE2 reports Hiveblood in the Monastery of the Keepers and during Breach content. In other areas, including hideouts, **last seen** marks the most recent confirmed reading for the current character. This number can be out of date. A dash means the character is unknown or has no saved reading yet. Enter a Breach area or visit the Monastery to get the first reading.

TrueSight saves character names and their latest Hiveblood balances locally beside the profile (`radar.hiveblood.json` for `radar.json`). Restarting the game or TrueSight preserves these readings. Gold is always read live. To clear the history, quit TrueSight and delete the Hiveblood file.

### Expedition

Open **Expedition → Reward prices** and enable **Load reward prices**. Choose the league and the game client's language. **Current** follows the first challenge league on [poe.ninja](https://poe.ninja/docs/api). **HC** selects the temporary hardcore league. The catalog works offline and searches English and Russian reward names and runes.

With **Show prices in game** enabled, connect to PoE2 and open Runeshape Combinations. While the game is focused, TrueSight uses Windows OCR locally to read visible rows. The prices replace the radar while the list is visible. Gold marks the highest priced recognized stack. Values below one Divine Orb are shown in Exalted Orbs. A dash means no exact exchange quote exists, for example for a random unique. A missing label means the row could not be recognized. Check the game language and Windows OCR language pack if rows are missing.

If game data becomes unavailable, Expedition can still scan a recognized game window while it has focus. Disconnecting stops game capture. Switching to settings, another application or another game window hides previous results. The offline catalog and the separate price download setting remain available.

Only league and price requests go to poe.ninja. Frames and recognized text stay in memory. Quotes refresh hourly, with another attempt after five minutes on failure. The [Runeshape catalog](https://poe2db.tw/Runeshape_Combinations) is bundled separately from live prices. To refresh it, save the English and Russian pages under `target/diagnostics/`, run `node tools/generate-runeshapes.cjs <english.html> <russian.html>` and update the resource digest.

### Atlas Revealer

Enable **Atlas Revealer** under **Atlas settings**, then open the **Endgame** tab in the game's world map. Type comma-separated terms to search map names and contents. In **Map categories**, enable routing, set the hop limit, and reorder categories to change which one supplies a map's label and route colors.

Manual searches also match map IDs with category routing switched off. When every match is off screen, a guide points toward a result and shows its grid coordinates and the match count. If no current map matches, a **Remembered** guide can point to a match previously seen in the same area session. It uses saved grid coordinates and does not invent routes through unloaded maps. Panning into empty fog does not guarantee that the client will supply more maps.

The **Biome filter** works independently of border colors. **Cities** clears the text search and selects Ezomyte, Faridun and Vaal. It filters by biome and does not verify usable tablet slots. Enabled route categories also show their targets outside the selected biomes. The search guide counts only matches in the selected biomes. Clear all biome switches to remove the filter.

For an opt-in DEV performance trace, set `TSOE_ATLAS_PERF=1` when launching from PowerShell and capture stderr. The trace reports calls and requested bytes for snapshot and camera reads, plus timing for tree building, route preparation, mark generation, rasterization, and window presentation. Quit from the tray to emit remaining samples.

The Atlas reserves the overlay while its first nodes load. During a short read interruption you may see a blank panel. TrueSight stops using a snapshot after 1.1 seconds without confirmation. Search can still show labels when links are unavailable. Route lines require confirmed links.

In **Ritual**, enable Rite predictions and edit reward weights. **Head of the King** opens when Ritual line mode is active. Select one or more chains there to highlight them on the Atlas.

## PoE2 diagnostics

DEV starts a new local journal in `target/diagnostics/radar-runs/` for each run. It records zone transitions, connection status, and changes in radar state and detected targets. With the game focused, press **F9** to add a scene snapshot without opening a form. A Windows notification sound confirms the mark was written. A separate error sound indicates a write failure. DEV also attempts a screenshot beside the journal. **F9** is reserved for marking in DEV.

In DEV, press **Ctrl+Shift+F9** while the game is focused or choose **Report a problem** from the tray menu. The capture is saved before the description window opens. Add what happened and what you expected, then return to the game. Closing the window keeps the capture.

Reports are stored locally in `dist/dev/bug-reports/`, one folder per report. Each contains the effective settings, a Radar and Atlas state snapshot, and up to two minutes of recent diagnostic events in memory. The screenshot captures the game window directly and adds the TrueSight overlay when it is visible over the same client area. Images are limited to 1366 × 768. If capture is unavailable, the report records the error. The directory holds up to 32 captures. Move or remove old report folders to free space. Reports and their descriptions stay on disk until you move or remove them.

Both builds use a client signature to locate game state. If reading game data fails, TrueSight retries the connection. When it can identify the game window, the settings header shows **Game data unavailable** and Expedition can still use that window. The executable hash is available in DEV diagnostics.

Set `$env:TSOE_FRAME_PERF = '1'` before launching DEV to log active work time by layer, including the median, p95 and p99, actual draws and reused frames. The timer excludes the scheduled wait. Quit through the tray to flush the last partial batch.

Run the following DEV commands in PowerShell. `--client-build` prints the running client's SHA-256 without reading game state. After a patch, use a local DEV build to verify that the signature and offsets still work for Radar and Atlas Revealer. Load a character into an area outside town for the Radar probes.

```powershell
.\dist\dev\tsoe.exe --client-build | Out-Host
.\dist\dev\tsoe.exe --probe --config .\radar.json | Out-Host
.\dist\dev\tsoe.exe --tiles --config .\radar.json | Out-Host
.\dist\dev\tsoe.exe --default-config | Out-Host
```

The `--probe` option reports the area, current resource readings, player coordinates, map state, detected objects, and path vertex counts. The `--tiles` option also lists tile paths for checking landmarks. If the radar stops recognizing game state or areas after a patch, start with `src/offsets.rs` and the game state reads in `src/game.rs`. For incorrect landmark detection, check `data/terrain-anchors.tsv` and `data/landmarks.tsv`.

For a repeatable comparison, run `./dist/dev/tsoe.exe --atlas-capture | Out-Host` from the repository root with the Atlas open. The DEV command saves loaded nodes, connections, client size, projected rectangles and cursor data under `target/diagnostics/` without process addresses. Run `./dist/dev/tsoe.exe --atlas-replay <snapshot.json> --config <profile.json> | Out-Host` to check bounds and filters offline. Recordings with geometry also print the number of marks and labels, the hovered grid position and a digest of the planned frame. Older graph-only captures still work. Replay does not open a window or access the game.

With the Endgame Atlas open, run `.\dist\dev\tsoe.exe --atlas-probe --config .\target\diagnostics\radar.json | Out-Host` to inspect Atlas nodes, connections and Ritual line state after a game patch. Launch DEV from PowerShell to see connection outcomes, profile or icon-atlas errors, and Radar scene summaries while the app runs.

## Verification

Run the Windows checks from the repository root. The script runs formatting, Clippy, tests in both configurations, optimized tests and both builds. It checks the Windows file versions against Cargo. The optional desktop run adds a hidden native GPUI test and Windows OCR on synthetic reward rows. It requires a working desktop and at least one English or Russian OCR pack.

```powershell
.\tools\verify.ps1
.\tools\verify.ps1 -Desktop
```

For a quick test during development, use a test filter.

```powershell
cargo +stable-x86_64-pc-windows-msvc test --locked --target x86_64-pc-windows-msvc --target-dir target navigation::tests
```

To test the settings window without the game, use a separate profile under `target/diagnostics/` with `"auto_connect": false`. Keep temporary diagnostics, screenshots, and test artifacts in that directory.

## Third-party materials

See the [third-party license notices](THIRD_PARTY_LICENSES.txt).

Atlas Revealer follows the behavior of GameHelper2 Atlas2 v2.9.0. The Rust implementation uses original overlay glyphs and references the game layouts documented in the two upstream projects. [Atlas2 v2.9.0](https://github.com/Gordin/GameHelper2/releases/tag/v2.9.0) · [GameHelper2](https://github.com/Gordin/GameHelper2) · [yokkenUA/Atlas](https://github.com/yokkenUA/Atlas)
