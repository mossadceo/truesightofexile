//! Terrain is assembled off the message thread. Only the active visit can
//! merge a completed scan with its remembered points and selection.
use super::*;

pub(super) struct InitialScan {
    pub(super) session: Session,
    pub(super) options: ScanOptions,
    pub(super) scanned_at: Instant,
    grid: Grid,
    tiles_ready: bool,
    contour: Contour,
    landmarks: Vec<Point>,
    observations: Vec<Point>,
}

impl InitialScan {
    pub(super) fn build(
        game: Arc<Game>,
        session: Session,
        area: Area,
        options: ScanOptions,
        expected: Option<usize>,
    ) -> mpsc::Receiver<Option<Self>> {
        let (send, receive) = mpsc::channel();
        thread::spawn(move || {
            let tiles = game.tile_data(session).unwrap_or_default();
            let ready = expected.is_none_or(|length| length == tiles.len());
            let next = if ready && game.is_current(session.world) {
                Self::read(&game, session, &area, options, &tiles)
                    .filter(|scene| expected.is_none() || scene.tiles_ready)
            } else {
                None
            };
            let _ = send.send(next);
        });
        receive
    }
    pub(super) fn read(
        game: &Game,
        session: Session,
        area: &game::Area,
        options: ScanOptions,
        tiles: &[u8],
    ) -> Option<Self> {
        let tiles = tiles.as_chunks::<{ offsets::TILE_STRIDE }>().0;
        let grid = game.terrain(session, tiles)?;
        let tiles_ready = tiles.len() == grid.tile_count();
        let player = game.position(session.render)?;
        if !grid.contains(player) {
            return None;
        }
        let contour = grid.contours().into();
        let code = &area.code;
        let landmarks = if tiles_ready {
            game.landmarks(
                &grid,
                code,
                tiles,
                #[cfg(feature = "diagnostics")]
                session,
            )
        } else {
            Vec::new()
        };

        let scanned_at = Instant::now();
        let observations = game.points(session, &grid, options);
        game.is_current(session.world).then_some(Self {
            session,
            options,
            scanned_at,
            grid,
            tiles_ready,
            contour,
            landmarks,
            observations,
        })
    }

    pub(super) fn belongs_to(&self, session: Session, options: ScanOptions) -> bool {
        self.session == session && self.options == options
    }

    pub(super) fn into_scene(self, memory: &mut Remembered, previous: Option<Scene>) -> Scene {
        let Self {
            session,
            grid,
            tiles_ready,
            contour,
            landmarks,
            observations,
            options,
            ..
        } = self;
        let mut scene = Scene {
            session,
            grid: Arc::new(grid),
            tiles_ready,
            contour,
            landmarks,
            points: Vec::new(),
            doors: HashSet::new(),
            routes: Vec::new(),
            selected: None,
            coop: None,
            point_scan: None,
            awaiting_points: false,
            scan_options: options,
            motion_cursor: 0,
            job: None,
            search: RouteSearch::default(),
            last_job: None,
            last_full: None,
            cached: HashMap::new(),
        };

        if let Some(old) = previous.filter(|old| old.session == session) {
            // Upgrading incomplete terrain invalidates routes, but not a user's target
            // or fresher positions already sampled by the live scene.
            scene.points = old.points;
            scene.coop = old.coop;
            scene.selected = old.selected;
            scene.motion_cursor = old.motion_cursor;
        }
        scene.set_points(observations, options, memory);
        scene
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scan() -> InitialScan {
        InitialScan {
            session: Session {
                world: WorldSession {
                    state: 1,
                    area: 2,
                    hash: 3,
                },
                render: 4,
            },
            options: ScanOptions::default(),
            scanned_at: Instant::now(),
            grid: Grid {
                width: 64,
                height: 1,
                walkable: vec![1; 64],
                tile_heights: vec![],
                sub_heights: vec![],
            },
            tiles_ready: true,
            contour: Arc::from([]),
            landmarks: vec![],
            observations: vec![],
        }
    }

    #[test]
    fn terrain_job_is_bound_to_the_visit_player_and_scan_options() {
        let prepared = scan();
        let mut session = prepared.session;
        let options = prepared.options;
        assert!(prepared.belongs_to(session, options));
        session.world.hash += 1;
        assert!(!prepared.belongs_to(session, options));
        session = prepared.session;
        session.render += 1;
        assert!(!prepared.belongs_to(session, options));
        for change in [
            ScanOptions {
                hide_sleeping: true,
                ..options
            },
            ScanOptions {
                auto_coop: true,
                ..options
            },
            ScanOptions {
                supplies_chest: true,
                ..options
            },
        ] {
            assert!(!prepared.belongs_to(prepared.session, change));
        }
    }

    #[test]
    fn first_frame_remembers_chests_and_upgrading_terrain_preserves_selection() {
        let mut memory = Remembered::default();
        let mut first = scan();
        first.tiles_ready = false;
        let mut chest = Point::fixture(8, first.grid.at([20, 0]), Kind::Other);
        chest.style = "supplies_chest".into();
        first.observations.push(chest.clone());
        let mut partial = first.into_scene(&mut memory, None);
        assert!(memory.static_points.contains_key(&8));
        partial.selected = Some(8);
        partial.cached.insert(8, (chest.position, vec![[20, 0]]));
        let full = scan().into_scene(&mut memory, Some(partial));
        assert_eq!(full.selected, Some(8));
        assert_eq!(full.points[0].id, 8);
        assert!(full.cached.is_empty());
        let revisited = scan().into_scene(&mut memory, None);
        assert_eq!(revisited.points[0].id, 8);
        let mut emptied = scan();
        chest.style = "used".into();
        emptied.observations.push(chest);
        let empty = emptied.into_scene(&mut memory, None);
        assert!(empty.points.is_empty() && memory.static_points.is_empty());
    }
}
