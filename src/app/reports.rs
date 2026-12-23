mod timing;
use super::*;
use crate::{bug_reports, map_ui::View};
use serde_json::json;
use std::{path::PathBuf, sync::mpsc, time::Duration};

#[derive(Default)]
pub(super) struct Reports {
    save: Option<mpsc::Receiver<io::Result<PathBuf>>>,
    last_frame: Option<Instant>,
    mode: Option<Mode>,
    timing: Option<timing::Timings>,
}

impl Reports {
    pub fn start() -> Self {
        bug_reports::start_run();
        Self {
            timing: std::env::var_os("TSOE_FRAME_PERF").map(|_| timing::Timings::default()),
            ..Self::default()
        }
    }

    pub fn finish(self) -> io::Result<()> {
        if let Some(timing) = self.timing {
            timing.flush();
        }
        if let Some(job) = self.save {
            job.recv().map_err(io::Error::other)??;
        }
        Ok(())
    }

    fn poll(&mut self, editor: &Editor, language: Language) {
        let Some(job) = &self.save else {
            return;
        };
        match job.try_recv() {
            Ok(Ok(path)) => editor.offer_report(path, language),
            Ok(Err(error)) => editor.offer_report_error(error.to_string()),
            Err(mpsc::TryRecvError::Disconnected) => {
                editor.offer_report_error("Report writer stopped".into())
            }
            Err(mpsc::TryRecvError::Empty) => return,
        }
        self.save = None;
    }
}

impl Runtime {
    pub(super) fn handle_reports(&mut self, actions: &Actions, paused: bool) {
        let editor = &self.editor;
        self.reports.poll(editor, self.settings.language);
        // A report may capture only the verified client, including window-only mode.
        let window = self.connection.window().map(ClientWindow::handle);
        let hotkey = window.is_some_and(platform::active) && !editor.capturing_hotkey();
        self.shell
            .set_report_hotkey(hotkey && !editor.report_open());
        let mark = actions.run_mark && hotkey;
        let report = actions.bug_report && self.reports.save.is_none() && !editor.report_open();
        if !mark && !report {
            return;
        }
        let game = self.connection.game();
        let world = game.and_then(|game| game.world());
        let session = world.and_then(|world| game?.player_session(world));
        let area = world.and_then(|world| {
            let game = game?;
            let area = game.area(world)?;
            let player = session.and_then(|s| game.position(s.render));
            let bounds = platform::game_bounds(window?)?;
            let view = session
                .and_then(|s| game.map_view(s, bounds.width, bounds.height, &self.settings, None));
            Some(json!({
                "code": area.code, "name": area.name, "instance": world.hash, "hub": area.hub,
                "client": game.diagnostic_client(),
                "player": player.map(|p| [p.x, p.y, p.z]),
                "view": view.map(View::diagnostic),
            }))
        });
        let bounds = window.and_then(platform::visible_game_bounds);
        let state = json!({
            "connection": format!("{:?}", self.connection.status()),
            "display": format!("{:?}", self.presenter.mode()),
            "area": area,
            "terrain_candidates": world.and_then(|s| bug_reports::current_terrain(s.hash)),
            "entity_scan": world.and_then(|s| bug_reports::current_scan(s.hash)),
            "bounds": bounds.map(|b| [b.x, b.y, b.width, b.height]),
            "radar_paused": paused,
            "radar_frame_visible": self.presenter.radar_view().is_some(),
            "radar": session.and_then(|s| self.radar.diagnostics(s)),
            "atlas": world.and_then(|s| self.atlas.diagnostics(s)),
            "atlas_marks": self.presenter.atlas_frame().map(|frame| json!({
                "total": frame.marks.len(), "sample": frame.marks.iter().take(128).map(|mark| format!("{mark:?}")).collect::<Vec<_>>(),
            })),
        });
        let mut screenshot = window
            .zip(bounds)
            .map(|(window, bounds)| self.overlay.report_window(window, bounds));
        if report {
            self.reports.save = Some(
                bug_reports::Capture::new(&self.settings, state.clone()).save(screenshot.take()),
            );
        }
        if mark {
            bug_reports::mark(state, screenshot);
        }
    }

    pub(super) fn record_frame(&mut self, now: Instant, delivery: Delivery) {
        let mode = self.presenter.mode();
        if let Some(timing) = &mut self.reports.timing {
            timing.record(mode, delivery, now.elapsed());
        }
        if self.reports.mode != Some(mode) {
            self.reports.mode = Some(mode);
            bug_reports::event("display", json!(format!("{mode:?}")));
            if let Mode::Hidden(reason) = mode {
                bug_reports::event(
                    "overlay_hidden",
                    json!(match reason {
                        Hidden::PassiveTree => "passive_tree",
                        Hidden::AtlasPending => "atlas_pending",
                        Hidden::Focus => "focus",
                        Hidden::Paused => "paused",
                        Hidden::NoGame => "no_game",
                        Hidden::Hub => "hub",
                        Hidden::NoView => "no_view",
                        Hidden::Recovering => "recovering",
                    }),
                );
            }
        }
        if matches!(
            mode,
            Mode::Radar | Mode::Hidden(Hidden::NoView | Hidden::Hub)
        ) && self
            .reports
            .last_frame
            .is_none_or(|at| now - at >= Duration::from_secs(1))
        {
            self.reports.last_frame = Some(now);
            self.radar.log_frame(self.presenter.radar_view());
        }
    }
}
