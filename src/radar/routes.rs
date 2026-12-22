//! A route job belongs to a single scene. Dropping it invalidates every
//! pending batch. Ordinary movement never invalidates a job on its own.
use super::*;

pub(super) struct RouteJob {
    pub(super) targets: Arc<[usize]>,
    pub(super) updates: mpsc::Receiver<RouteBatch>,
}

pub(super) struct RouteBatch {
    pub(super) finished_search: Option<RouteSearch>,
    pub(super) selected: Option<usize>,
    pub(super) routes: Vec<Route>,
    pub(super) cached: HashMap<usize, (Position, Vec<[usize; 2]>)>,
}

impl Scene {
    pub(super) fn invalidate_routes(&mut self) {
        self.job = None;
        self.last_job = None;
        self.last_full = None;
        self.cached.clear();
        self.routes.clear();
    }

    /// A target can disappear between the fast selected route and the final
    /// batch. Check only submitted and visible targets when a scan arrives.
    pub(super) fn reconcile_routes(&mut self, previous: &[Point]) {
        let current = &self.points;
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
        self.routes.retain(|route| !lost(route.id));
        self.cached.retain(|&id, _| !lost(id));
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

    pub(super) fn update_routes(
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
            match job.updates.try_recv() {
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
                    updated |= memory.runestones.insert(point.id);
                }
                if options.hide_reached {
                    updated |= memory.reached.insert(point.id);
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
        // Bound work on dense maps and keep the selected target first.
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
        let ids: Arc<[usize]> = targets.iter().map(|target| target.0).collect();
        let active = Arc::downgrade(&ids);
        self.job = Some(RouteJob {
            targets: ids,
            updates: job,
        });
        std::thread::spawn(move || {
            let mut batch = RouteBatch {
                finished_search: None,
                selected,
                routes: Vec::new(),
                cached: HashMap::new(),
            };
            let count = targets.len();
            for (id, target, color, chosen) in targets {
                if active.strong_count() == 0 {
                    return;
                }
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
