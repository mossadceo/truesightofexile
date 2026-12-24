//! Selection and route lifetimes belong to a single scene. Ordinary movement
//! never invalidates a job on its own.
mod worker;
use super::*;
use worker::{Request, Worker};

type Cache = HashMap<usize, (Position, Vec<[usize; 2]>)>;

#[derive(Default)]
pub(super) struct Routes {
    pub selected: Option<usize>,
    pub visible: Vec<Route>,
    pub job: Option<RouteJob>,
    pub last_job: Option<Instant>,
    pub last_full: Option<Instant>,
    pub cached: Cache,
    worker: Worker,
}

struct Target {
    id: usize,
    position: Position,
    color: [u8; 3],
    chosen: bool,
}

pub(super) struct RouteJob {
    pub targets: Arc<[usize]>,
    pub updates: mpsc::Receiver<RouteBatch>,
}

#[derive(Default)]
pub(super) struct RouteSet {
    pub routes: Vec<Route>,
    pub cached: Cache,
}

pub(super) enum RouteBatch {
    Selected(Route),
    Complete(RouteSet),
}

impl Routes {
    pub fn with_selection(selected: Option<usize>) -> Self {
        Self {
            selected,
            ..Default::default()
        }
    }

    pub fn invalidate(&mut self) {
        self.job = None;
        self.last_job = None;
        self.last_full = None;
        self.cached.clear();
        self.visible.clear();
    }

    /// A target can disappear between the fast selected route and the final
    /// batch. Check only submitted and visible targets when a scan arrives.
    pub fn reconcile(&mut self, previous: &[Point], current: &[Point]) {
        let lost = |id: usize| {
            let Some(old) = previous.iter().find(|p| p.id == id) else {
                return true;
            };
            !current
                .iter()
                .any(|p| p.id == id && p.kind == old.kind && p.style == old.style)
        };
        let reschedule = self.selected.is_some_and(lost)
            || self
                .job
                .as_ref()
                .is_some_and(|job| job.targets.iter().copied().any(lost));
        if reschedule {
            self.job = None;
            self.last_job = None;
        }
        self.visible.retain(|route| !lost(route.id));
        self.cached.retain(|&id, _| !lost(id));
    }

    fn select(
        &mut self,
        points: &[Point],
        player: Position,
        settings: &Settings,
        reached: &HashSet<usize>,
    ) -> bool {
        let candidates = points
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

    /// Only this scene owns the receiver. A cancelled request cannot deliver
    /// either the fast selected route or its later full result to a new scene.
    fn collect(&mut self) -> bool {
        let Some(job) = &self.job else {
            return false;
        };
        match job.updates.try_recv() {
            Ok(RouteBatch::Selected(route)) => {
                self.visible.retain(|old| old.id != route.id);
                self.visible.push(route);
                true
            }
            Ok(RouteBatch::Complete(batch)) => {
                self.job = None;
                let changed = self.visible != batch.routes;
                self.cached = batch.cached;
                self.visible = batch.routes;
                changed
            }
            Err(mpsc::TryRecvError::Empty) => false,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.job = None;
                false
            }
        }
    }
}

impl Scene {
    pub(super) fn update_routes(
        &mut self,
        player: Position,
        memory: &mut Remembered,
        settings: &Settings,
        now: Instant,
    ) -> bool {
        let routes = &mut self.routes;
        let mut updated = if settings.show_routes {
            routes.collect()
        } else {
            routes.job = None;
            routes.worker = Worker::default();
            routes.cached.clear();
            let changed = !routes.visible.is_empty();
            routes.visible.clear();
            changed
        };
        if routes.job.is_some() {
            return updated;
        }
        let options = &settings.routes;
        if routes.last_job.is_some_and(|time| {
            now - time < Duration::from_millis(options.interval_ms.clamp(5, 1000))
        }) {
            return updated;
        }
        routes.last_job = Some(now);
        let full = routes.last_full.is_none_or(|time| {
            now - time >= Duration::from_millis(options.full_interval_ms.clamp(1000, 10000))
        });
        if full {
            routes.last_full = Some(now);
        }
        let range = f32::from(options.reached_distance.clamp(1, 500));
        for point in &self.points {
            if distance(player, point.position) < range {
                if options.hide_sockets_near && point.sockets.is_some() {
                    updated |= memory.runestones.insert(point.id);
                }
                if options.hide_reached {
                    updated |= memory.reached.insert(point.id);
                }
            }
        }
        if routes.select(&self.points, player, settings, &memory.reached) {
            routes.visible.clear();
            updated = true;
        }
        if !settings.show_routes {
            return updated;
        }
        let selected = routes.selected;
        let mut targets: Vec<_> = self
            .points
            .iter()
            .filter_map(|point| {
                let style = route_style(point, settings, &memory.reached)?;
                let chosen = options.selected && selected == Some(point.id);
                let automatic = options.multiple;
                (chosen || automatic).then_some(Target {
                    id: point.id,
                    position: point.position,
                    color: if chosen { [255, 204, 92] } else { style.color },
                    chosen,
                })
            })
            .collect();
        targets.sort_by(|a, b| {
            b.chosen
                .cmp(&a.chosen)
                .then_with(|| distance(player, a.position).total_cmp(&distance(player, b.position)))
        });
        // Bound work on dense maps and keep the selected target first.
        targets.truncate(12);
        if targets.is_empty() {
            updated |= !routes.visible.is_empty();
            routes.visible.clear();
            routes.cached.clear();
            return updated;
        }
        let request = Request {
            player,
            targets,
            doors: self.doors.clone(),
            cached: if full {
                HashMap::new()
            } else {
                std::mem::take(&mut routes.cached)
            },
            budget: Duration::from_millis(options.interval_ms.clamp(80, 160)),
            smooth: options.smooth,
            reuse: options.reuse_segments.min(20),
        };
        routes.job = routes.worker.submit(&self.grid, request);
        if routes.job.is_none() {
            routes.last_job = None;
        }
        updated
    }
}

fn route_style(
    point: &Point,
    settings: &Settings,
    reached: &HashSet<usize>,
) -> Option<crate::settings::Style> {
    let style = settings.style(&point.style);
    (style.path
        && style.show
        && style.size > 0
        && !(settings.routes.hide_reached && reached.contains(&point.id)))
    .then_some(style)
}

pub(super) fn route_candidate(
    point: &Point,
    settings: &Settings,
    reached: &HashSet<usize>,
) -> bool {
    route_style(point, settings, reached).is_some()
}
