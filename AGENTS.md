# Repository Guidelines

## Project Structure

TrueSight Of Exile is a Windows Rust application with a native GPUI Kit settings window and an in-game radar overlay.

- `src/main.rs` handles startup and coordinates the radar loop. `connection.rs`, `game.rs`, `memory.rs`, and `offsets.rs` handle game attachment and data access.
- `src/overlay.rs` draws the radar. `map_ui.rs`, `poi.rs`, and `navigation.rs` handle map state, point classification, and routing.
- `src/settings_window.rs` and `src/settings_window/view.rs` provide a shared settings interface for desktop and in-game use. `settings.rs` and `route_presets.rs` manage profiles and presets.
- `data/` contains checked-in assets and factory defaults. Put all temporary diagnostic files, logs, screenshots, QA profiles, and test artifacts under `target/diagnostics/`.

## Build, Test, and Run

Use Rust 1.95 or newer, the `x86_64-pc-windows-msvc` target, Visual Studio C++ Build Tools, and the Windows SDK. See the shader compiler setup for optimized builds. [README](README.md)

- Finish every completed change by running `.\build.ps1` successfully. Use `dist/tsoe.exe` for Release and `dist/dev/tsoe.exe` for local DEV diagnostics. Distribute only Release. Use `target/` as the sole Cargo target directory.
- Run `cargo +stable-x86_64-pc-windows-msvc test --locked --target x86_64-pc-windows-msvc --target-dir target`. Add a filter such as `navigation::tests` to run a subset.
- Launch `.\dist\tsoe.exe --config .\target\diagnostics\radar.json` for desktop smoke tests. Set `"auto_connect": false` in the QA profile. Preserve user profiles, presets, and custom atlases during cleanup.
- For PoE2 updates, see [diagnostics in the README](README.md#poe2-diagnostics) before changing offsets, map state, or terrain anchors.

## Coding Style and Tests

Use four-space indentation, `snake_case` for modules and functions, and `PascalCase` for types. Run `cargo fmt --check` before submitting. Reuse the shared GPUI view for both window modes and update Russian and English UI strings together.

Use Rust’s built-in `#[test]` in the module under test. Name tests for the behavior they verify, such as `route_uses_opening_in_wall`. Cover regressions with deterministic fixtures where possible. For profile changes, check that existing JSON still loads. For UI changes, verify the affected modes on Windows and record which modes you exercised.

## Commits and Pull Requests

Use short, plain-language commit subjects. In the PR, describe the change and list verification commands and results. Link the relevant issue when available and include a screenshot for visible UI changes. Commit only reusable source, tests, documentation, and bundled assets.
