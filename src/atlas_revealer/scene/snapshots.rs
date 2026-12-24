use super::*;
use std::thread::{self, JoinHandle};

const READ_INTERVAL: Duration = Duration::from_millis(275);
// Tolerate short reads during panning, but never project stale widget addresses
// indefinitely. This is separate from the lifetime of the remembered maps.
const MAX_AGE: Duration = READ_INTERVAL.saturating_mul(4);

// Children and offsets can change while the same panel is open. Retain
// identity for comparing visits independently of the snapshot's lifetime.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Visit {
    session: WorldSession,
    world_ui: usize,
    address: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Request {
    session: WorldSession,
    panel: Panel,
    at: Instant,
}

struct Job {
    request: Request,
    worker: JoinHandle<Option<(Instant, Snapshot)>>,
}

#[derive(Default)]
pub(super) struct Snapshots {
    pending: Option<Job>,
    last: Option<Request>,
}

impl Snapshots {
    pub(super) fn invalidate(&mut self) {
        // Keep ownership of any running job. No second read can overlap it.
        self.last = None;
    }

    pub(super) fn finish(&mut self) {
        if let Some(job) = self.pending.take() {
            let _ = job.worker.join();
        }
    }

    fn accepts(&self, request: Request, session: WorldSession, panel: Panel) -> bool {
        self.last == Some(request)
            && request.session == session
            && panel.contains_snapshot(request.panel)
    }

    fn poll(
        &mut self,
        game: &Arc<Game>,
        session: WorldSession,
        panel: Panel,
        now: Instant,
    ) -> Option<(Instant, Snapshot)> {
        let mut result = None;
        if self
            .pending
            .as_ref()
            .is_some_and(|job| job.worker.is_finished())
        {
            let job = self.pending.take().unwrap();
            let read = job.worker.join().ok().flatten();
            if self.accepts(job.request, session, panel)
                && let Some((at, snapshot)) = read
                && now.saturating_duration_since(at) < MAX_AGE
                && game.is_current(session)
            {
                result = Some((at, snapshot));
            }
        }
        if self.pending.is_none()
            && self.last.is_none_or(|last| {
                last.session != session
                    || last.panel != panel
                    || now.duration_since(last.at) >= READ_INTERVAL
            })
        {
            let request = Request {
                session,
                panel,
                at: now,
            };
            self.last = Some(request);
            let game = Arc::clone(game);
            self.pending = Some(Job {
                request,
                worker: thread::spawn(move || {
                    if !game.is_current(session) {
                        return None;
                    }
                    let snapshot = Snapshot::read(&game, panel)?;
                    (game.is_current(session)
                        && Panel::find(&game, session)
                            .is_some_and(|current| current.contains_snapshot(panel)))
                    .then(|| (Instant::now(), snapshot))
                }),
            });
        }
        result
    }
}

impl Scene {
    pub(super) fn enter_panel(&mut self, session: WorldSession, panel: Panel) {
        let visit = Visit {
            session,
            world_ui: panel.world_ui,
            address: panel.address,
        };
        if self.visit.is_some_and(|previous| previous != visit) {
            self.clear();
        } else if self
            .cache
            .as_ref()
            .is_some_and(|c| !panel.contains_snapshot(c.panel))
        {
            self.suspend_visit();
        }
        self.visit = Some(visit);
    }

    pub(super) fn suspend_visit(&mut self) {
        self.snapshots.invalidate();
        self.discard_snapshot();
    }

    fn discard_snapshot(&mut self) {
        self.cache = None;
        self.invalidate_picture();
        self.ritual.suspend();
    }

    pub(super) fn refresh_snapshot(
        &mut self,
        game: &Arc<Game>,
        session: WorldSession,
        now: Instant,
    ) -> PanelState {
        let observed = Panel::observe(game, session);
        let PanelState::Ready(panel) = observed else {
            return self.without_panel(observed, session, now);
        };
        self.enter_panel(session, panel);
        if let Some((observed, mut snapshot)) = self.snapshots.poll(game, session, panel, now) {
            if let Some(area) = game.area(session).filter(|area| !area.hub) {
                mark_running_map(&mut snapshot, &area.code, &self.map_starts.1);
            }
            self.track_starts(session, &snapshot);
            if let Some(cache) = &self.cache {
                self.ritual
                    .observe_nodes(&cache.snapshot.nodes, &snapshot.nodes);
            }
            #[cfg(feature = "diagnostics")]
            crate::bug_reports::event(
                "atlas",
                serde_json::json!({
                    "panel_children":panel.count,"instance":session.hash,"nodes":snapshot.nodes.len(),
                    "links_confirmed":snapshot.edges.is_some(),"unread_nodes":snapshot.unread_nodes,
                }),
            );
            let previous_change = self.cache.as_ref().map(|cache| cache.changed_at);
            let cache = Cache::new(session, panel, observed, snapshot, self.cache.take());
            if Some(cache.changed_at) != previous_change {
                self.history.observe(&cache);
            }
            self.cache = Some(cache);
        }
        self.expire_unconfirmed(now);
        PanelState::Ready(panel)
    }

    pub(super) fn without_panel(
        &mut self,
        observed: PanelState,
        session: WorldSession,
        now: Instant,
    ) -> PanelState {
        // A visible panel can be rebuilding its children. The next complete
        // observation will confirm whether this is still the same visit.
        if observed == PanelState::Loading
            && self.visit.is_some_and(|visit| visit.session == session)
        {
            self.suspend_visit();
            return PanelState::Loading;
        }
        // A failed observation alone reserves the screen only for a short time.
        if observed == PanelState::Unavailable
            && self.cache.as_ref().is_some_and(|cache| {
                cache.session == session
                    && now.saturating_duration_since(cache.confirmed_at) < MAX_AGE
            })
        {
            self.invalidate_picture();
            self.snapshots.invalidate();
            return PanelState::Loading;
        }
        #[cfg(feature = "diagnostics")]
        if self.cache.is_some() {
            crate::bug_reports::event(
                "atlas",
                serde_json::json!({"state":format!("{observed:?}")}),
            );
        }
        self.clear();
        observed
    }

    fn track_starts(&mut self, session: WorldSession, snapshot: &Snapshot) {
        let starts = snapshot
            .nodes
            .iter()
            .filter(|node| matches!(node.state, State::Accessible | State::InProgress))
            .map(|node| node.grid);
        if self.map_starts.0 != Some(session)
            || snapshot
                .nodes
                .iter()
                .any(|node| node.state == State::InProgress)
        {
            self.map_starts = (Some(session), starts.collect());
        } else {
            self.map_starts.1.extend(starts);
        }
    }

    pub(super) fn expire_unconfirmed(&mut self, now: Instant) {
        if self
            .cache
            .as_ref()
            .is_some_and(|c| now.saturating_duration_since(c.confirmed_at) >= MAX_AGE)
        {
            #[cfg(feature = "diagnostics")]
            crate::bug_reports::event("atlas", serde_json::json!({"state":"snapshot_expired"}));
            self.discard_snapshot();
            // The currently pending refresh can still be valid for this panel.
        }
    }
}

#[test]
fn closing_the_panel_invalidates_even_a_matching_late_snapshot() {
    let session = WorldSession {
        state: 1,
        area: 2,
        hash: 3,
    };
    let panel = Panel::fixture();
    let request = Request {
        session,
        panel,
        at: Instant::now(),
    };
    let mut snapshots = Snapshots {
        last: Some(request),
        ..Default::default()
    };
    assert!(snapshots.accepts(request, session, panel));
    assert!(!snapshots.accepts(request, WorldSession { hash: 4, ..session }, panel));
    snapshots.invalidate();
    assert!(!snapshots.accepts(request, session, panel));
}
