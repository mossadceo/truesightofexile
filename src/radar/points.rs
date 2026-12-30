use super::*;
const EXIT_LANDMARK_RADIUS: f32 = 100.0;

impl Scene {
    pub(super) fn suspend(&mut self) {
        self.routes.invalidate();
        self.point_scan = None;
        self.awaiting_points = true;
        self.points.clear();
        self.doors.clear();
        self.coop = None;
        self.motion_cursor = 0;
    }

    pub(super) fn collect_points(&mut self, options: ScanOptions, memory: &mut Remembered) -> bool {
        let mut changed = false;
        if let Some(scan) = &self.point_scan {
            match scan.try_recv() {
                Ok(observations) => {
                    self.point_scan = None;
                    if self.scan_options == options {
                        self.set_points(observations, options, memory);
                        changed = true;
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.point_scan = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        changed
    }

    pub(super) fn poll_points(
        &mut self,
        game: &Arc<Game>,
        options: ScanOptions,
        memory: &mut Remembered,
        refresh: bool,
    ) -> bool {
        let mut changed = self.collect_points(options, memory);
        if (refresh || self.scan_options != options) && self.point_scan.is_none() {
            let (send, receive) = mpsc::channel();
            self.point_scan = Some(receive);
            self.scan_options = options;
            let game = Arc::clone(game);
            let grid = Arc::clone(&self.grid);
            let session = self.session;
            std::thread::spawn(move || {
                let observations = game.observations(session, &grid, options);
                if game.is_current(session.world) {
                    let _ = send.send(observations);
                }
            });
        }
        if let Some(companion) = &mut self.coop {
            changed |= game.refresh_position(companion, &self.grid);
        }
        let started = Instant::now();
        for i in 0..self.points.len() {
            if i % 16 == 0 && started.elapsed() >= Duration::from_millis(3) {
                break;
            }
            changed |= game.refresh_position(&mut self.points[self.motion_cursor], &self.grid);
            self.motion_cursor = (self.motion_cursor + 1) % self.points.len();
        }
        changed
    }

    pub(super) fn set_points(
        &mut self,
        observations: Observations,
        options: ScanOptions,
        memory: &mut Remembered,
    ) {
        let Observations {
            mut markers,
            mut companions,
            open_doors,
            used,
            breach_count,
            closed_breaches,
        } = observations;
        let mut companion = if companions.len() == 1 {
            companions.pop()
        } else {
            None
        };
        self.awaiting_points = false;
        // A completed scan may contain older coordinates than the last rendered frame.
        let positions: HashMap<_, _> = self
            .points
            .iter()
            .chain(self.coop.iter())
            .filter_map(|point| point.motion_key().map(|key| (key, point.position)))
            .collect();
        for point in markers.iter_mut().chain(companion.iter_mut()) {
            if let Some(position) = point.motion_key().and_then(|key| positions.get(&key)) {
                point.position = *position;
            }
        }
        let previous_points = std::mem::replace(&mut self.points, markers);
        self.coop = companion;
        for id in used {
            memory.static_points.remove(&id);
        }
        let doors = open_doors
            .into_iter()
            .flat_map(|position| {
                let (x, y) = (position.x as usize, position.y as usize);
                let rows = y.saturating_sub(1)..=y.saturating_add(1).min(self.grid.height - 1);
                let cols = x.saturating_sub(1)..=x.saturating_add(1).min(self.grid.width - 1);
                rows.flat_map(move |row| cols.clone().map(move |col| [col, row]))
            })
            .collect();
        if self.doors != doors {
            self.doors = doors;
            self.routes.invalidate();
        }
        let tile =
            |position: Position| [position.x, position.y].map(|v| v as usize / offsets::TILE_CELLS);
        if let Some(count) = breach_count {
            memory.breach_count = count;
        }
        for position in closed_breaches {
            memory.breaches.insert(tile(position), None);
        }
        if !options.hide_sleeping {
            for point in self.points.extract_if(.., |p| p.style == "breach") {
                let key = tile(point.position);
                if !matches!(memory.breaches.get(&key), Some(None)) {
                    memory.breaches.insert(key, Some(point));
                }
            }
            self.points
                .extend(memory.breaches.values().flatten().cloned());
            let mut seen = HashSet::new();
            for point in &self.points {
                seen.insert(point.id);
                if matches!(
                    point.style.as_str(),
                    "supplies_chest"
                        | "abyss_crack"
                        | "abyss_pit"
                        | "research_strongbox"
                        | "armourer_strongbox"
                ) {
                    memory.static_points.insert(point.id, point.clone());
                }
            }
            self.points.extend(
                memory
                    .static_points
                    .values()
                    .filter(|point| !seen.contains(&point.id))
                    .cloned(),
            );
        }
        let mut previews = Vec::new();
        for landmark in &self.landmarks {
            if landmark.style == "breach" {
                if options.hide_sleeping || memory.breach_count == 0 {
                    continue;
                }
                match memory.breaches.get(&tile(landmark.position)) {
                    Some(Some(portal)) => {
                        if self.routes.selected == Some(landmark.id) {
                            self.routes.selected = Some(portal.id);
                        }
                        if memory.reached.contains(&landmark.id) {
                            memory.reached.insert(portal.id);
                        }
                    }
                    Some(None) => {}
                    None => previews.push(landmark),
                }
                continue;
            }
            if let Some(point) = self
                .points
                .iter_mut()
                .filter(|point| {
                    (point.kind == landmark.kind
                        || matches!((point.kind, landmark.kind), (Kind::Exit, Kind::Landmark)))
                        && (landmark.kind != Kind::Landmark || landmark.style == point.style)
                        && if landmark.name == "Corpse-snake Venom" {
                            point.name == landmark.name
                        } else {
                            distance(point.position, landmark.position)
                                < if landmark.kind == Kind::Exit {
                                    EXIT_LANDMARK_RADIUS
                                } else {
                                    45.0
                                }
                        }
                })
                .min_by(|a, b| {
                    distance(a.position, landmark.position)
                        .total_cmp(&distance(b.position, landmark.position))
                })
            {
                if matches!(landmark.kind, Kind::Exit | Kind::Quest | Kind::BossArena) {
                    point.name.clone_from(&landmark.name);
                }
            } else {
                self.points
                    .push(remembered_exit(landmark, &previous_points).clone());
            }
        }
        // Other encounters can reserve the same floor. Never guess which subset is Breach.
        if previews.len() + memory.breaches.len() == memory.breach_count {
            self.points.extend(previews.into_iter().cloned());
        }
        self.points
            .sort_by_key(|point| (std::cmp::Reverse(point.kind), point.id));
        self.motion_cursor %= self.points.len().max(1);
        self.routes.reconcile(&previous_points, &self.points);
    }
}
pub(super) fn remembered_exit<'a>(landmark: &'a Point, previous: &'a [Point]) -> &'a Point {
    if landmark.kind != Kind::Exit {
        return landmark;
    }
    previous
        .iter()
        .filter(|point| {
            point.kind == Kind::Exit
                && !point.is_terrain_derived()
                && point.id != landmark.id
                && point.name == landmark.name
                && distance(point.position, landmark.position) < EXIT_LANDMARK_RADIUS
        })
        .min_by(|a, b| {
            distance(a.position, landmark.position)
                .total_cmp(&distance(b.position, landmark.position))
        })
        .unwrap_or(landmark)
}
