use super::routes::{RouteBatch, RouteJob, RouteSet};
use super::*;
use super::{points::remembered_exit, routes::route_candidate};

#[test]
fn coop_centers_between_players_and_stops_before_the_next_scan() {
    let player = Position {
        x: 10.0,
        y: 30.0,
        z: 4.0,
    };
    let other = Point::fixture(
        2,
        Position {
            x: 40.0,
            y: 10.0,
            z: -2.0,
        },
        Kind::Other,
    );
    assert_eq!(
        radar_center(player, Some(&other), true),
        Position {
            x: 25.0,
            y: 20.0,
            z: 1.0
        }
    );
    assert_eq!(radar_center(player, Some(&other), false), player);
    assert_eq!(radar_center(player, None, true), player);
}

#[test]
fn named_exit_keeps_the_last_entity_position_when_it_unloads() {
    let point = |id, x, name: &str| {
        let mut point = Point::fixture(id, Position { x, y: 0.0, z: 0.0 }, Kind::Exit);
        point.name = name.to_owned();
        point
    };
    let landmark = point(1 << 31, 150.0, "Cemetery of the Eternals");
    let resolved = point(10, 124.0, &landmark.name);
    let unrelated = point(11, 144.0, "Forgotten Riches");
    let distant = point(12, 300.0, &landmark.name);
    let other_tile = point((1 << 31) + 1, 142.0, &landmark.name);
    let previous = [unrelated, distant, other_tile, resolved];
    let pinned = remembered_exit(&landmark, &previous);
    assert_eq!(pinned.id, 10);
    assert_eq!(pinned.position.x, 124.0);
    assert_eq!(remembered_exit(&landmark, &[]).id, landmark.id);
}

fn fixture(settings: &Settings) -> Scene {
    let position = |x| Position { x, y: 0.0, z: 0.0 };
    Scene {
        session: Session {
            world: WorldSession {
                state: 0,
                area: 0,
                hash: 0,
            },
            render: 0,
        },
        grid: Arc::new(Grid {
            width: 120,
            height: 1,
            walkable: vec![1; 120],
            tile_heights: vec![],
            sub_heights: vec![],
        }),
        tiles_ready: true,
        contour: Arc::from([]),
        landmarks: vec![],
        points: vec![
            Point::fixture(1, position(20.0), Kind::Quest),
            Point::fixture(2, position(70.0), Kind::Boss),
            Point::fixture(3, position(100.0), Kind::Exit),
        ],
        doors: HashSet::new(),
        routes: Routes::with_selection(Some(1)),
        coop: None,
        point_scan: None,
        awaiting_points: false,
        scan_options: scan_options(settings),
        motion_cursor: 0,
    }
}

#[test]
fn breach_previews_require_the_map_count_and_yield_to_confirmed_positions() {
    let settings = Settings::default();
    let mut scene = fixture(&settings);
    let mut memory = Remembered::default();
    let options = ScanOptions::default();
    let breach = |id, x, kind| {
        let mut point = Point::fixture(id, Position { x, y: 1.0, z: 0.0 }, kind);
        point.style = "breach".into();
        point
    };
    scene.landmarks = vec![
        breach((1 << 31) + 1, 25.5, Kind::Landmark),
        breach((1 << 31) + 2, 90.5, Kind::Landmark),
    ];
    let count = |n| Observations {
        breach_count: Some(n),
        ..Default::default()
    };
    for n in [0, 1, 3] {
        scene.set_points(count(n), options, &mut memory);
        assert!(scene.points.is_empty());
    }
    scene.set_points(count(2), options, &mut memory);
    assert_eq!(scene.points.len(), 2);
    assert!(scene.points.iter().all(Point::is_terrain_derived));
    scene.routes.selected = Some((1 << 31) + 1);
    memory.reached.insert((1 << 31) + 1);
    let mut confirmed = count(2);
    confirmed.markers.push(breach(7, 25.0, Kind::Other));
    confirmed
        .markers
        .push(Point::fixture(8, scene.grid.at([90, 0]), Kind::Other));
    scene.set_points(confirmed, options, &mut memory);
    assert_eq!(scene.points.len(), 3);
    assert_eq!(scene.routes.selected, Some(7));
    assert!(memory.reached.contains(&7));
    scene.set_points(Observations::default(), options, &mut memory);
    assert_eq!(scene.points.len(), 2);
    assert!(
        scene
            .points
            .iter()
            .any(|p| p.id == 7 && p.position.x == 25.0)
    );
    assert!(scene.points.iter().any(|p| p.position.x == 90.5));
    scene.set_points(
        count(2),
        ScanOptions {
            hide_sleeping: true,
            ..options
        },
        &mut memory,
    );
    assert!(scene.points.is_empty());
    let mut closed = count(2);
    closed.closed_breaches.push(Position {
        x: 25.5,
        y: 1.0,
        z: 0.0,
    });
    scene.set_points(closed, options, &mut memory);
    scene.set_points(count(2), options, &mut memory);
    assert_eq!(scene.points.len(), 1);
    assert_eq!(scene.points[0].position.x, 90.5);
}

#[test]
fn marker_styles_cannot_open_doors_select_a_companion_or_forget_an_object() {
    let settings = Settings::default();
    let mut scene = fixture(&settings);
    let mut memory = Remembered::default();
    let mut markers = scene.points.clone();
    for (point, style) in markers.iter_mut().zip(["used", "open_door", "coop"]) {
        point.style = style.to_owned();
    }
    let peer = Point::fixture(8, scene.grid.at([42, 0]), Kind::Other);
    memory.static_points.insert(1, markers[0].clone());
    scene.set_points(
        Observations {
            markers,
            ..Default::default()
        },
        scan_options(&settings),
        &mut memory,
    );
    assert_eq!(scene.points.len(), 3);
    assert!(scene.doors.is_empty() && scene.coop.is_none());
    assert!(memory.static_points.contains_key(&1));
    scene.set_points(
        Observations {
            companions: vec![peer.clone()],
            open_doors: vec![scene.grid.at([0, 0]), scene.grid.at([119, 0])],
            used: vec![1],
            ..Default::default()
        },
        scan_options(&settings),
        &mut memory,
    );
    assert_eq!(
        scene.doors,
        HashSet::from([[0, 0], [1, 0], [118, 0], [119, 0]])
    );
    assert_eq!(scene.coop.as_ref().unwrap().id, 8);
    assert!(scene.points.is_empty() && memory.static_points.is_empty());
    scene.set_points(
        Observations {
            companions: vec![peer.clone(), peer],
            ..Default::default()
        },
        scan_options(&settings),
        &mut memory,
    );
    assert!(scene.coop.is_none() && scene.doors.is_empty());
}

#[test]
fn temporary_player_loss_reuses_terrain_but_requires_fresh_observations() {
    let settings = Settings::default();
    let mut scene = fixture(&settings);
    let grid = Arc::clone(&scene.grid);
    let player = scene.session;
    let known = Some(player.world);
    let points = scene.points.clone();
    let (scan, rx) = mpsc::channel();
    scene.point_scan = Some(rx);
    let (terrain, rx) = mpsc::channel();
    let mut world = World {
        session: Some(player),
        scene: Some(scene),
        building: Some(rx),
        area: Some(Area::default()),
        ..Default::default()
    };
    assert!(world.observe_player(known, None));
    assert!(world.session.is_none() && world.area.is_none());
    assert!(scan.send(Observations::default()).is_err() && terrain.send(None).is_err());
    assert!(world.observe_player(known, Some(player)));
    let scene = world.scene.as_mut().unwrap();
    assert!(Arc::ptr_eq(&grid, &scene.grid));
    assert!(scene.awaiting_points && scene.points.is_empty());
    let (scan, rx) = mpsc::channel();
    scene.point_scan = Some(rx);
    scan.send(Observations {
        markers: points,
        ..Default::default()
    })
    .unwrap();
    assert!(scene.collect_points(scan_options(&settings), &mut Remembered::default()));
    assert!(!scene.awaiting_points);
    assert_eq!(scene.routes.selected, Some(1));
    assert_eq!(scene.points.len(), 3);
}

#[test]
fn parked_terrain_is_dropped_on_another_player_or_world() {
    let settings = Settings::default();
    let player = fixture(&settings).session;
    let other_world = WorldSession {
        hash: 77,
        ..player.world
    };
    let other_player = Session {
        render: 55,
        ..player
    };
    for (current, next) in [
        (None, None),
        (Some(other_world), None),
        (Some(player.world), Some(other_player)),
    ] {
        let scene = fixture(&settings);
        let mut world = World {
            session: Some(player),
            scene: Some(scene),
            ..Default::default()
        };
        world.observe_player(Some(player.world), None);
        assert!(world.scene.is_some());
        world.observe_player(current, next);
        assert!(world.scene.is_none());
    }
}

fn complete(job: RouteJob) -> RouteSet {
    let RouteBatch::Complete(batch) = job.updates.recv_timeout(Duration::from_secs(2)).unwrap()
    else {
        panic!("expected the full set of routes");
    };
    batch
}

#[test]
fn routes_follow_visibility_and_independent_display_options() {
    let mut settings = Settings::default();
    settings.routes.selected = true;
    for key in ["quest", "boss", "exit"] {
        settings.styles.get_mut(key).unwrap().path = true;
    }
    let position = |x| Position { x, y: 0.0, z: 0.0 };
    let mut scene = fixture(&settings);
    let now = Instant::now();
    let mut memory = Remembered::default();
    scene.update_routes(position(0.0), &mut memory, &settings, now);
    assert!(memory.reached.contains(&1));
    assert_eq!(scene.routes.selected, Some(2));
    let batch = complete(scene.routes.job.take().unwrap());
    assert_eq!(batch.routes[0].path.last().unwrap().x, 70.0);

    let player = position(0.0);
    scene.update_routes(
        player,
        &mut memory,
        &settings,
        now + Duration::from_millis(79),
    );
    assert!(scene.routes.job.is_none());
    scene.update_routes(
        player,
        &mut memory,
        &settings,
        now + Duration::from_millis(80),
    );
    complete(scene.routes.job.take().unwrap());

    settings.styles.get_mut("boss").unwrap().show = false;
    scene.update_routes(
        position(0.0),
        &mut memory,
        &settings,
        now + Duration::from_secs(1),
    );
    assert_eq!(scene.routes.selected, Some(3));
    let batch = complete(scene.routes.job.take().unwrap());
    assert_eq!(batch.routes[0].path.last().unwrap().x, 100.0);

    settings.styles.get_mut("boss").unwrap().show = true;
    scene.routes.selected = None;
    for (seconds, selected, multiple, endpoints) in [
        (2, true, false, &[70.0][..]),
        (3, false, true, &[100.0, 70.0][..]),
        (4, true, true, &[100.0, 70.0][..]),
    ] {
        settings.routes.selected = selected;
        settings.routes.multiple = multiple;
        scene.update_routes(
            position(0.0),
            &mut memory,
            &settings,
            now + Duration::from_secs(seconds),
        );
        let job = scene.routes.job.take().unwrap();
        if selected && multiple {
            let RouteBatch::Selected(route) =
                job.updates.recv_timeout(Duration::from_secs(1)).unwrap()
            else {
                panic!("expected the selected path first");
            };
            assert_eq!(route.id, 2);
        }
        let batch = complete(job);
        let actual: Vec<_> = batch
            .routes
            .iter()
            .map(|route| route.path.last().unwrap().x)
            .collect();
        assert_eq!(actual, endpoints);
        let boss = batch.routes.last().unwrap();
        let color = if selected {
            [255, 204, 92]
        } else {
            settings.style("boss").color
        };
        assert_eq!(boss.color, color);
        scene.routes.visible = batch.routes;
    }
    assert!(!scene.routes.visible.is_empty());
    settings.routes.selected = false;
    settings.routes.multiple = false;
    scene.update_routes(
        position(0.0),
        &mut memory,
        &settings,
        now + Duration::from_secs(5),
    );
    assert!(scene.routes.job.is_none());
    assert!(scene.routes.visible.is_empty());

    settings.show_routes = false;
    settings.routes.multiple = true;
    settings.routes.hide_reached = true;
    settings.routes.reached_distance = 1;
    let target = scene.points.last().unwrap();
    let (target_position, id) = (target.position, target.id);
    assert!(!memory.reached.contains(&id));
    scene.update_routes(
        target_position,
        &mut memory,
        &settings,
        now + Duration::from_secs(6),
    );
    assert!(memory.reached.contains(&id));
    assert!(scene.routes.job.is_none());

    settings.show_routes = true;
    settings.routes.selected = true;
    settings.routes.multiple = false;
    settings.routes.hide_reached = false;
    scene.points = vec![Point::fixture(2, position(73.0), Kind::Boss)];
    scene.routes.selected = Some(2);
    scene.routes.last_job = None;
    scene.routes.last_full = Some(now + Duration::from_secs(7));
    scene.routes.cached = HashMap::from([(
        2,
        (
            position(70.0),
            vec![[0, 0], [10, 0], [20, 0], [30, 0], [40, 0], [50, 0], [70, 0]],
        ),
    )]);
    for (elapsed_ms, target, endpoint) in [(7000, 73.0, 70.0), (7100, 76.0, 76.0)] {
        scene.points[0].position = position(target);
        scene.update_routes(
            player,
            &mut memory,
            &settings,
            now + Duration::from_millis(elapsed_ms),
        );
        let batch = complete(scene.routes.job.take().unwrap());
        assert_eq!(batch.routes[0].path.last().unwrap().x, endpoint);
        assert_eq!(batch.cached[&2].0.x, endpoint);
        scene.routes.cached = batch.cached;
    }
}

#[test]
fn remembered_areas_keep_recent_visits_and_evict_the_oldest() {
    let mut areas = VecDeque::new();
    for hash in 0..16 {
        area_memory(&mut areas, hash).reached.insert(hash as usize);
    }
    assert!(area_memory(&mut areas, 0).reached.contains(&0));
    area_memory(&mut areas, 16);
    assert_eq!(areas.len(), 16);
    assert!(area_memory(&mut areas, 1).reached.is_empty());
}
#[test]
fn route_candidates_require_an_explicit_path_flag_even_for_tiles_and_bosses() {
    let mut settings = Settings::default();
    let position = Position {
        x: 1.0,
        y: 1.0,
        z: 0.0,
    };
    let tile = Point::fixture(1 << 31, position, Kind::Quest);
    let boss = Point::fixture(2, position, Kind::Boss);
    for point in [tile, boss] {
        settings.styles.get_mut(&point.style).unwrap().path = false;
        assert!(!route_candidate(&point, &settings, &HashSet::new()));
        settings.styles.get_mut(&point.style).unwrap().path = true;
        assert!(route_candidate(&point, &settings, &HashSet::new()));
        assert!(!route_candidate(
            &point,
            &settings,
            &HashSet::from([point.id])
        ));
        settings.styles.get_mut(&point.style).unwrap().show = false;
        assert!(!route_candidate(&point, &settings, &HashSet::new()));
    }
}

#[test]
fn supplies_visibility_rejects_an_older_scan_and_requests_another() {
    let mut settings = Settings {
        hide_sleeping: true,
        ..Default::default()
    };
    settings.styles.get_mut("supplies_chest").unwrap().show = false;
    let mut scene = fixture(&settings);
    let (send, receive) = mpsc::channel();
    scene.point_scan = Some(receive);
    send.send(Observations::default()).unwrap();
    settings.styles.get_mut("supplies_chest").unwrap().show = true;
    let next = scan_options(&settings);
    assert!(!scene.collect_points(next, &mut Remembered::default()));
    assert_eq!(scene.points.len(), 3);
    assert!(scene.point_scan.is_none());
    assert_ne!(scene.scan_options, next);
}

#[test]
fn switching_league_preserves_radar_but_a_path_change_cancels_the_batch() {
    let settings = Settings::default();
    let mut scene = fixture(&settings);
    let (send, receive) = mpsc::channel();
    scene.routes.job = Some(RouteJob {
        targets: Arc::from([1]),
        updates: receive,
    });
    let mut radar = Radar {
        icons: None,
        dirty: false,
        world: World {
            scene: Some(scene),
            ..World::default()
        },
    };
    let mut next = settings.clone();
    next.expedition.enabled = !settings.expedition.enabled;
    next.expedition.league = crate::expedition::League::Hc;
    radar.configure(&settings, &next, None);
    assert!(!radar.dirty);
    assert!(radar.world.scene.as_ref().unwrap().routes.job.is_some());
    next.routes.smooth = !settings.routes.smooth;
    radar.configure(&settings, &next, None);
    assert!(radar.dirty);
    assert!(
        send.send(RouteBatch::Complete(RouteSet::default()))
            .is_err()
    );
}

#[test]
fn disconnect_rejects_the_outstanding_terrain_and_forgets_all_visits() {
    let (send, receive) = mpsc::channel();
    let mut radar = Radar {
        icons: None,
        dirty: false,
        world: World {
            building: Some(receive),
            ..World::default()
        },
    };
    area_memory(&mut radar.world.remembered, 17)
        .reached
        .insert(8);
    radar.disconnect();
    assert!(radar.world.remembered.is_empty());
    assert!(send.send(None).is_err());
}

#[test]
fn dropping_one_target_rejects_the_late_batch_but_motion_keeps_it() {
    let settings = Settings::default();
    let mut scene = fixture(&settings);
    let options = scan_options(&settings);
    let mut memory = Remembered::default();
    let (send, updates) = mpsc::channel();
    scene.routes.job = Some(RouteJob {
        targets: Arc::from([1, 2]),
        updates,
    });
    scene.routes.visible = vec![
        Route {
            id: 1,
            path: vec![],
            color: [1, 2, 3],
        },
        Route {
            id: 2,
            path: vec![],
            color: [4, 5, 6],
        },
    ];
    scene.routes.last_job = Some(Instant::now());
    let mut points = scene.points.clone();
    points[1].position.x += 1.0;
    scene.set_points(
        Observations {
            markers: points.clone(),
            ..Default::default()
        },
        options,
        &mut memory,
    );
    assert!(scene.routes.job.is_some());
    assert_eq!(scene.routes.visible.len(), 2);
    points.retain(|point| point.id != 2);
    scene.set_points(
        Observations {
            markers: points,
            ..Default::default()
        },
        options,
        &mut memory,
    );
    assert!(scene.routes.last_job.is_none());
    assert_eq!(scene.routes.visible.len(), 1);
    assert_eq!(scene.routes.visible[0].id, 1);
    assert!(
        send.send(RouteBatch::Complete(RouteSet::default()))
            .is_err()
    );
}

#[test]
#[ignore = "timing sample, run in isolation with --release"]
fn route_batch_latency() {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut settings = Settings {
        show_routes: true,
        ..Default::default()
    };
    settings.routes.selected = true;
    settings.routes.multiple = true;
    settings.routes.hide_reached = false;
    settings.routes.interval_ms = 80;
    settings.routes.smooth = true;
    settings.styles.get_mut("quest").unwrap().path = true;
    let (w, h) = (128, 64);
    for wall in [false, true] {
        for count in [1, 12] {
            let mut scene = fixture(&settings);
            let mut walkable = vec![1; w * h];
            if wall {
                for y in 0..h - 9 {
                    walkable[y * w + w / 2] = 0;
                }
            }
            scene.grid = Arc::new(Grid {
                width: w,
                height: h,
                walkable,
                tile_heights: vec![],
                sub_heights: vec![],
            });
            scene.points = (1..=count)
                .map(|id| Point::fixture(id, scene.grid.at([109, id * 4]), Kind::Quest))
                .collect();
            let start = Instant::now();
            let mut memory = Remembered::default();
            let mut samples = Vec::new();
            let mut geometry = DefaultHasher::new();
            for tick in 0..272 {
                let player = scene.grid.at([12 + tick % 13, 30 + tick % 3]);
                let now = start + Duration::from_millis(80 * tick as u64);
                let before = Instant::now();
                scene.update_routes(player, &mut memory, &settings, now);
                while scene.routes.job.is_some() {
                    assert!(before.elapsed() < Duration::from_secs(2));
                    std::thread::yield_now();
                    scene.update_routes(player, &mut memory, &settings, now);
                }
                if tick >= 16 {
                    samples.push(before.elapsed());
                }
                assert_eq!(scene.routes.visible.len(), count);
                for route in &scene.routes.visible {
                    route.id.hash(&mut geometry);
                    route.color.hash(&mut geometry);
                    for p in &route.path {
                        [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()].hash(&mut geometry);
                    }
                }
            }
            samples.sort_unstable();
            let us = |p: usize| {
                samples[(p * samples.len()).div_ceil(100) - 1].as_secs_f64() * 1_000_000.
            };
            eprintln!(
                "RouteBatch wall={wall} targets={count} samples={} geometry={:016x} p50_us={:.1} p95_us={:.1} p99_us={:.1}",
                samples.len(),
                geometry.finish(),
                us(50),
                us(95),
                us(99)
            );
        }
    }
}
