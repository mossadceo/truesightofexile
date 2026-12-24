# TrueSight Of Exile 2.0

TSOE ships as one Windows executable. GPUI owns the settings windows on the main thread. A runtime thread owns the command window, overlay surfaces and feature controllers. Background jobs return data to the controller that requested it. Their results can arrive after a setting, a window or an area has changed.

## Following a frame

1. [Startup](src/main.rs) verifies embedded resources and selects the profile or a DEV command. The first instance holds the named mutex. A second launch for the same profile activates the existing settings window.
2. [Runtime](src/app.rs) pumps [shell](src/shell.rs) messages, polls the profile, updates the connection, then samples focus and hotkeys. The tray and hotkeys belong to the command window. Closing settings hides the window. Quitting flushes the latest accepted edit.
3. [Expedition](src/expedition.rs) polls prices independently of overlay availability. [Layer selection](src/app/screen.rs) probes the lower priority layers lazily. Only one layer can own a frame.
4. [Presenter](src/app/presentation.rs) commits the visible state after successful output. It can reuse a frame only while the matching layer and bounds are still visible. A lost surface invalidates both graphics windows and forces a redraw. Retries back off from 100 ms to 2 s. The command window, editor and tray stay alive.
5. [Cadence](src/app/cadence.rs) uses absolute deadlines at the Radar monitor's cadence. It resets the deadline on a mode or monitor change. Other active views use 16 ms ticks. No game or lost focus allows an 80 ms idle tick.

| First applicable observation | Result |
| --- | --- |
| Neither game nor companion window has focus | Hide the overlay |
| Game has focus and Expedition has fresh, visible price labels | Show prices |
| No game data or no client bounds | Hide the overlay |
| Passive tree is open | Hide the overlay |
| Atlas owns the panel | Show Atlas, or leave the overlay blank while waiting |
| Radar is paused, hidden in a hub, or has no usable view | Hide the overlay |
| Radar is ready | Draw or reuse Radar |

The in-game editor and Ritual window can keep a map visible. Only game focus permits OCR. Pausing Radar leaves Atlas and Expedition available.

## Which results can still be used?

[Connection](src/connection.rs) distinguishes user intent, a recognized [client window](src/platform.rs) and a successful game attachment. Window identity includes the process ID. Disabling connection drops the client and pending attachment. A recognized window can still support Expedition during an attachment failure. Switching clients discards both map sessions and the previously displayed frame.

[Game](src/game.rs) exposes a world session for Atlas and a player session for Radar. A world identifies the game state, area and instance hash. The player session also identifies the player render object. [Entity reads](src/game/entities.rs), [terrain reads](src/game/terrain.rs), [landmark lookup](src/game/landmarks.rs) and [point classification](src/poi/entity.rs) are separate steps. Keep classification tests independent of the client.

### Radar

- [Terrain](src/radar/terrain.rs) builds a scene in the background. Accept the result only for the current player session and scan options. A partial scene remains usable while full tile data loads. Merge newer motion and target selection when replacing it. The last 16 areas retain exploration state.
- [Point scans](src/radar/points.rs) use the same `ScanOptions` for starting and accepting a job. Sleeping entities, co-op and supplies chests affect the inputs. A transient loss of player data in the same world keeps the grid but requires fresh points before drawing again.
- [Routes](src/radar/routes.rs) retain paths across movement. A door change, a relevant style or route edit, or a missing target invalidates affected work. Each scene starts a [worker](src/radar/routes/worker.rs) on demand. One queued request and a private reply channel per job bound the work. The chosen route can arrive before the full batch of up to 12 paths. Dropping the job cancels the search. [Navigation](src/navigation.rs) checks the stop condition every 256 expansions and reuses search storage.
- [Rendering](src/overlay.rs) normally caches the static contour separately from moving marks. The combined surface remains the fallback. Set `TSOE_LEGACY_RADAR=1` before launch to compare the two paths.

### Atlas and Ritual

[Panel observation](src/atlas_revealer/reader.rs) distinguishes unavailable, closed, loading and ready. [Snapshots](src/atlas_revealer/scene/snapshots.rs) allow one pending read, validate the request against the current panel and world, and expire 1.1 s after the last confirmed sample. An identical read renews freshness without rebuilding the graph.

If a world read fails while Atlas is open, the scene drops its snapshot, hides predictions and waits for a new observation. The same panel in the same world can recover the user's Ritual choices. A different panel, a confirmed close or 800 ms of continuous world absence ends the visit. Disconnecting clears the world immediately.

Nodes with unknown links can supply labels and search results. Routes require confirmed edges. [History](src/atlas_revealer/scene/history.rs) keeps map descriptions for the owning world across panel closes. It supplies directional hints without retaining widgets or edges.

[Planning](src/atlas_revealer/scene/plan.rs), [projection](src/atlas_revealer/scene/projection.rs) and [painting](src/atlas_revealer/scene/paint.rs) have different inputs. Panning changes coordinates. Hover can change highlights. Neither requires rebuilding the route graph. [Ritual](src/atlas_revealer/ritual/session.rs) owns the observed chain, plan and selection. GPUI displays a snapshot and sends toggles back. Show its window only when an Atlas frame is on screen.

### Expedition

[Market](src/expedition/market.rs) downloads quotes when enabled. The bundled reward catalog works offline. [Scanner](src/expedition/scanner.rs) owns capture, Windows OCR and a one-sample channel. A focus, client, language or quotes change retires the scanner. Matching rows reuse their marks. Each sample must still match the client bounds and be less than 1.5 s old from capture. Slow or failed recognition releases the screen.

## Editing and saving

Both modes use [one GPUI view](src/settings_window/view.rs) and [typed controls](src/settings_window/view/fields.rs). A valid edit publishes an immutable settings snapshot paired with its decoded [icon sheet](src/icons.rs). [Store](src/profiles.rs) rejects edits made against an older snapshot. Autosave starts after 180 ms of inactivity. Completion of a previous save cannot mark a newer edit clean.

[The watcher](src/profiles/watch.rs) checks clean profiles every 500 ms. A tray reload also reopens custom icons and saves unsaved edits to a recovery copy. [File replacement](src/profiles/files.rs) checks the expected bytes and retains the displaced backup on a late conflict. Shutdown waits for a pending writer and attempts to persist the latest edit even if the runtime unwinds.

[Profile migrations](src/settings/migrations.rs) apply historical defaults to unversioned JSON. Default and unversioned profiles stay unversioned for 1.x compatibility. An explicit `"schema_version": 2` opts out of historical value substitutions. See [settings](README.md#settings) before choosing that format. Presets have their own [import and export rules](src/route_presets.rs).

## Regression checks

Run `.\tools\verify.ps1 -Desktop` from the repository root on Windows. The desktop option exercises both GPUI modes in both languages and Windows OCR on synthetic rows. The default checks also run in [Windows CI](.github/workflows/windows.yml). Keep local profiles and recordings under `target/diagnostics/`.

- For layer changes, extend the [transition and recovery tests](src/app/presentation/tests.rs). For drawing changes, compare [cached and combined pixels](src/overlay/tests.rs).
- For Atlas changes, use [DEV capture and replay](README.md#poe2-diagnostics). A graph-only recording tests filtering. A recording with geometry also exercises the planned marks, labels, hover and segment digest.
- For route changes, compare the geometry digest before interpreting p50, p95 and p99. The opt-in benchmark includes job submission and result delivery on synthetic grids. Run it on an idle machine.

```powershell
cargo +stable-x86_64-pc-windows-msvc test --locked --release --target x86_64-pc-windows-msvc --target-dir target -- --ignored --exact radar::tests::route_batch_latency --nocapture --test-threads=1
```

For a live check, use a separate QA profile. Check a hub, loading, area re-entry, both map sizes, controller and co-op, then open Atlas, toggle Ritual and inspect Expedition rewards. Switch focus to settings and back, move between monitors, disconnect and reconnect. Verify tray activation and exit. Set `TSOE_FRAME_PERF=1` or `TSOE_ATLAS_PERF=1` in DEV to compare active work and frame reuse on the same scenes. Measure game frame times separately.
