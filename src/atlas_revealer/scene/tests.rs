use super::paint::segment_visible;
use super::paint::{
    paint_content, paint_search_guide, route_chevron, route_segment_visible, show_map,
};
use super::plan::first_category;
use super::projection::estimate_atlas_projection;
use super::*;
use crate::atlas_revealer::reader::{Node, Widget};

fn canal_cache() -> Cache {
    let node = Node {
        widget: Widget {
            address: 0,
            index: 8,
        },
        grid: [-92, 48],
        id: "MapCanal".into(),
        name: "Canal".into(),
        biome: 0,
        state: State::Locked,
        badges: vec![],
        badge_widgets: vec![],
        recruit_row: None,
        content_labels: vec![],
        tokens: vec![],
    };
    let snapshot = Snapshot {
        nodes: vec![node],
        edges: Some(vec![]),
        unread_nodes: 0,
    };
    let session = WorldSession {
        state: 1,
        area: 2,
        hash: 3,
    };
    Cache::new(session, Panel::fixture(), Instant::now(), snapshot, None)
}

#[test]
fn recruitment_filter_keeps_matching_fogged_outposts_only() {
    let nodes = [
        (49, State::Locked),
        (19, State::Accessible),
        (49, State::Completed),
        (255, State::Locked),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (row, state))| Node {
        widget: Widget { address: 0, index },
        grid: [index as i32, 0],
        id: super::super::recruits::OUTPOST.into(),
        name: "Recruitment Outpost".into(),
        state,
        biome: 0,
        recruit_row: Some(row),
        content_labels: vec![],
        tokens: vec![],
        badges: vec![],
        badge_widgets: vec![],
    })
    .collect();
    let cache = Cache::new(
        WorldSession {
            state: 0,
            area: 0,
            hash: 0,
        },
        Panel::fixture(),
        Instant::now(),
        Snapshot {
            nodes,
            edges: Some(vec![]),
            unread_nodes: 0,
        },
        None,
    );
    let mut settings = AtlasSettings {
        show_recruits: true,
        hide_locked: true,
        only_selected_categories: true,
        ..Default::default()
    };
    settings.recruit_filter.fill(false);
    settings.recruit_filter[49] = true;
    let plan = cache.prepare(&settings, Language::En);
    assert_eq!(plan.maps.len(), 1);
    assert!(plan.maps[0].visible && plan.maps[0].selected);
    assert_eq!(plan.maps[0].name, "Recruit · Gemling Shieldbearer");
    settings.recruit_filter.fill(false);
    assert!(cache.prepare(&settings, Language::En).maps.is_empty());
}

#[test]
fn query_matches_names_or_content_as_alternatives() {
    let query = query("  Арбитр ,  grand   MIRROR, ");
    for (name, content, found) in [
        ("Убежище Арбитра", "", true),
        ("Other", "Contains Grand Mirror", true),
        ("Dunes", "Ritual", false),
    ] {
        let mut node = canal_cache().snapshot.nodes.pop().unwrap();
        node.name = name.to_owned();
        node.content_labels = vec![content.into()];
        let map = &MapContent::index(&[node])[0];
        for index in [Some(1), None] {
            assert_eq!(
                map.text
                    .lookup(&query, &AtlasSettings::default(), Language::En, index)
                    .unwrap()
                    .found,
                found
            );
        }
    }
}

#[test]
fn shared_map_names_keep_localization_and_content_specific_to_each_node() {
    let node = |id: &str, name: &str, label: &str| {
        let mut node = canal_cache().snapshot.nodes.pop().unwrap();
        node.id = id.to_owned();
        node.name = name.to_owned();
        node.content_labels = vec![label.to_owned()];
        node
    };
    let maps = MapContent::index(&[
        node("MapCanal", "Canal", "Breach"),
        node("MapCanal", "Canal", "Ritual"),
        node("MapCanal", "Канал", "Breach"),
        node("MapWater", "Канал", "Abyss"),
    ]);
    let settings = AtlasSettings::default();
    let matches = |term: &str| {
        let query = query(term);
        maps.iter()
            .map(|map| {
                map.text
                    .lookup(&query, &settings, Language::Ru, None)
                    .unwrap()
                    .found
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(matches("RITUAL"), [false, true, false, false]);
    assert_eq!(matches("Канал"), [false, false, true, true]);
    assert_eq!(matches("mapcanal"), [true, true, true, false]);
    assert_eq!(maps[2].text.name(), "Канал");
}

#[test]
fn unloaded_recruits_use_the_same_two_names_and_filter_as_loaded_maps() {
    use crate::atlas_revealer::recruits::{OUTPOST, TROOPS, troop};
    let mut node = canal_cache().snapshot.nodes.pop().unwrap();
    node.id = OUTPOST.into();
    node.name = "Recruitment Outpost".into();
    node.recruit_row = Some(49);
    let index = troop(49).unwrap();
    let grid = node.grid;
    let create = |nodes| {
        Cache::new(
            canal_cache().session,
            Panel::fixture(),
            Instant::now(),
            Snapshot {
                nodes,
                edges: Some(vec![]),
                unread_nodes: 0,
            },
            None,
        )
    };
    let loaded = create(vec![node]);
    let unloaded = create(vec![]);
    let mut history = SearchHistory::default();
    history.observe(&loaded);
    let mut settings = AtlasSettings {
        show_recruits: true,
        hide_locked: true,
        ..Default::default()
    };
    for (name, language) in [
        (TROOPS[index].0, Language::En),
        (TROOPS[index].1, Language::Ru),
    ] {
        settings.search = name.to_owned();
        settings.recruit_filter[index] = true;
        assert!(loaded.prepare(&settings, language).maps[0].search_match);
        assert_eq!(history.missing(&unloaded, &settings, language), [grid]);
        settings.recruit_filter[index] = false;
        assert!(loaded.prepare(&settings, language).maps.is_empty());
        assert!(history.missing(&unloaded, &settings, language).is_empty());
    }
    settings.hide_locked = false;
    settings.search = "Recruitment Outpost".into();
    assert!(
        history
            .missing(&unloaded, &settings, Language::En)
            .is_empty()
    );
    settings.show_recruits = false;
    assert_eq!(history.missing(&unloaded, &settings, Language::En), [grid]);
}

#[test]
fn panel_close_and_brief_world_loss_preserve_maps_until_continuous_absence() {
    let cache = canal_cache();
    let session = cache.session;
    let mut scene = Scene::default();
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    assert!(scene.without_world(now, || unreachable!()).is_none());
    scene.observe_session(session);
    scene.history.observe(&cache);
    scene.map_starts = (Some(cache.session), BTreeSet::from([[-92, 48]]));
    scene.cache = Some(cache);
    scene.clear();
    assert!(scene.cache.is_none());
    assert!(scene.history.maps.contains_key(&[-92, 48]));
    assert!(scene.without_world(now, || true).is_none());
    assert!(scene.without_world(at(799), || true).is_none());
    scene.observe_session(session);
    assert!(scene.without_world(at(900), || true).is_none());
    assert!(scene.without_world(at(1700), || false).is_none());
    assert!(scene.without_world(at(1800), || true).is_none());
    assert!(scene.without_world(at(2599), || true).is_none());
    assert!(scene.history.maps.contains_key(&[-92, 48]));
    assert!(scene.map_starts.1.contains(&[-92, 48]));
    assert!(scene.without_world(at(2600), || true).is_none());
    assert!(scene.history.maps.is_empty());
    assert!(scene.map_starts.1.is_empty());
    assert!(scene.without_world(at(2601), || unreachable!()).is_none());
}

fn chain_plan(grid: &[Grid]) -> Arc<ritual::Planner> {
    Arc::new(ritual::Planner {
        ready: true,
        paths: vec![ritual::Chain {
            grid: grid.to_vec(),
            label: String::new(),
            rewards: vec![[None, None]; grid.len() - 1],
        }],
        ..Default::default()
    })
}

#[test]
fn missing_world_hides_atlas_until_the_visit_is_confirmed_or_expires() {
    let cache = canal_cache();
    let (session, panel, now) = (cache.session, cache.panel, cache.confirmed_at);
    let mut scene = Scene::default();
    assert!(scene.without_world(now, || unreachable!()).is_none());
    scene.observe_session(session);
    scene.enter_panel(session, panel);
    scene.cache = Some(cache);
    let path = [[1, 1], [2, 2]];
    let planner = chain_plan(&path);
    scene.ritual.selection.replace(Some(planner.clone()));
    scene.toggle_path(&path);
    let color = scene.selection().paths[path.as_slice()];
    assert!(matches!(
        scene.without_world(now, || false),
        Some(FrameUpdate::Waiting)
    ));
    assert!(scene.cache.is_none());
    assert!(!scene.selection().planner.as_ref().unwrap().ready);

    scene.observe_session(session);
    scene.enter_panel(session, panel);
    scene.ritual.selection.replace(Some(planner));
    assert_eq!(scene.selection().paths.get(path.as_slice()), Some(&color));

    assert!(matches!(
        scene.without_world(now, || true),
        Some(FrameUpdate::Waiting)
    ));
    assert!(
        scene
            .without_world(now + Duration::from_millis(800), || true)
            .is_none()
    );
    assert!(scene.selection().paths.is_empty());
    assert!(scene.visit.is_none());
}

#[test]
fn disconnect_forgets_maps_immediately() {
    let cache = canal_cache();
    let mut scene = Scene::default();
    scene.observe_session(cache.session);
    scene.history.observe(&cache);
    scene.map_starts = (Some(cache.session), BTreeSet::from([[-92, 48]]));
    scene.reset_world();
    assert!(scene.history.maps.is_empty());
    assert!(scene.map_starts.1.is_empty());
    assert!(
        scene
            .without_world(Instant::now(), || unreachable!())
            .is_none()
    );
}

#[test]
fn manual_search_finds_distant_maps_without_turning_on_category_routes() {
    let cache = canal_cache();
    let session = cache.session;
    let settings = AtlasSettings {
        only_selected_categories: true,
        search: "mapcanal".into(),
        groups: vec![],
        ..AtlasSettings::default()
    };
    let prepared = cache.prepare(&settings, Language::En);
    assert!(prepared.maps[0].visible && prepared.maps[0].selected);
    assert!(prepared.segments.is_empty());
    let bounds = Bounds {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };
    let mut labels = vec![];
    let mut centers = BTreeMap::from([([-92, 48], [-7000, 100])]);
    cache.guide_search(&prepared, &centers, &BTreeMap::new(), bounds, &mut labels);
    assert!(
        labels
            .iter()
            .any(|m| matches!(m, Mark::Label { text, .. } if text.contains("Canal [-92, 48]")))
    );
    labels.clear();
    centers.clear();
    cache.guide_search(&prepared, &centers, &BTreeMap::new(), bounds, &mut labels);
    assert!(
        labels
            .iter()
            .any(|m| matches!(m, Mark::Label { text, .. } if text.contains("[-92, 48]")))
    );
    labels.clear();
    centers.insert([-92, 48], [100, 100]);
    cache.guide_search(&prepared, &centers, &BTreeMap::new(), bounds, &mut labels);
    assert!(labels.is_empty());
    let mut history = SearchHistory::default();
    history.observe(&cache);
    assert!(history.missing(&cache, &settings, Language::En).is_empty());
    let unloaded = Cache::new(
        session,
        Panel::fixture(),
        Instant::now(),
        Snapshot {
            nodes: vec![],
            edges: Some(vec![]),
            unread_nodes: 0,
        },
        None,
    );
    history.observe(&unloaded);
    assert_eq!(
        history.missing(&unloaded, &settings, Language::En),
        [[-92, 48]]
    );
    let mut next = unloaded;
    next.session.hash += 1;
    history.observe(&next);
    assert!(history.missing(&next, &settings, Language::En).is_empty());
    let mut settings = settings;
    settings.search.clear();
    settings.biome_filter = super::super::settings::city_biomes();
    let mut cache = cache;
    for biome in 0..16 {
        cache.snapshot.nodes[0].biome = biome;
        let filtered = cache.prepare(&settings, Language::Ru);
        assert_eq!(
            filtered.maps.iter().any(|m| m.visible && m.selected),
            matches!(biome, 6..=8)
        );
    }
}

#[test]
fn abyss_route_reaches_spring_with_a_fissure_without_depths() {
    let cache = canal_cache();
    let mut snapshot = cache.snapshot;
    let mut spring = canal_cache().snapshot.nodes.pop().unwrap();
    spring.widget.index += 1;
    snapshot.nodes[0].state = State::Accessible;
    spring.id = "MapSpring_".into();
    spring.name = "Spring".into();
    spring.grid = [-91, 48];
    spring.badges = vec![6, 68];
    snapshot.edges = Some(vec![[snapshot.nodes[0].grid, spring.grid]]);
    snapshot.nodes.push(spring);
    let cache = Cache::new(cache.session, cache.panel, Instant::now(), snapshot, None);
    let mut settings = AtlasSettings::default();
    for group in &mut settings.groups {
        group.route = group.name == "Abyss";
    }
    assert_eq!(cache.prepare(&settings, Language::En).segments.len(), 1);
    let abyss = settings
        .groups
        .iter_mut()
        .find(|g| g.name == "Abyss")
        .unwrap();
    abyss.stock.insert("Abyssal Fissure".into(), false);
    assert!(cache.prepare(&settings, Language::En).segments.is_empty());
}

#[test]
fn cities_keep_lineage_routes_separate_from_search_results() {
    let node = |x, biome, id: &str, state| Node {
        widget: Widget {
            address: 0,
            index: x as usize,
        },
        grid: [x, 0],
        id: id.into(),
        name: id.into(),
        biome,
        state,
        badges: vec![],
        badge_widgets: vec![],
        recruit_row: None,
        content_labels: vec![],
        tokens: vec![],
    };
    let snapshot = Snapshot {
        nodes: vec![
            node(0, 6, "City", State::Accessible),
            node(1, 0, "MapUberBoss_JadeCitadel", State::Locked),
            node(2, 0, "MapUberBoss_JadeCitadel", State::Completed),
            node(3, 0, "Other", State::Locked),
        ],
        edges: Some(vec![[[0, 0], [1, 0]], [[0, 0], [2, 0]], [[0, 0], [3, 0]]]),
        unread_nodes: 0,
    };
    let session = WorldSession {
        state: 0,
        area: 0,
        hash: 0,
    };
    let cache = Cache::new(session, Panel::fixture(), Instant::now(), snapshot, None);
    let mut settings = AtlasSettings {
        biome_filter: super::super::settings::city_biomes(),
        hide_completed: false,
        only_selected_categories: true,
        ..AtlasSettings::default()
    };
    let lineage = settings
        .groups
        .iter_mut()
        .find(|g| g.name == "Lineage Maps")
        .unwrap();
    lineage.route = true;
    let colors = (lineage.text, lineage.background);
    let plan = cache.prepare(&settings, Language::En);
    assert_eq!(plan.maps.len(), 3);
    assert!(plan.maps[0].search_match);
    for map in &plan.maps[1..] {
        assert!(map.visible && map.selected && !map.search_match);
        assert_eq!(map.group, Some(colors));
    }
    assert_eq!(plan.segments.len(), 1);
    assert!(plan.segments.contains_key(&[[0, 0], [1, 0]]));
    settings.hide_completed = true;
    assert!(!cache.prepare(&settings, Language::En).maps[2].visible);
    settings.search = "City".into();
    assert_eq!(cache.prepare(&settings, Language::En).maps.len(), 1);
}

#[test]
fn route_segment_requires_a_map_on_screen() {
    let bounds = Bounds {
        x: 0,
        y: 0,
        width: 2560,
        height: 1440,
    };
    let from = [1800, -100];
    let to = [2800, 1500];
    assert!(segment_visible(from, to, bounds));
    assert!(!route_segment_visible(from, to, bounds));
    assert!(route_segment_visible([2400, 900], to, bounds));
}

#[test]
fn unloaded_target_direction_uses_live_atlas_axes() {
    let bounds = Bounds {
        x: 0,
        y: 0,
        width: 800,
        height: 600,
    };
    let rects: BTreeMap<_, _> = (0..3)
        .flat_map(|x| {
            (0..3).map(move |y| {
                (
                    [x, y],
                    (
                        [
                            400.0 - 20.0 * x as f32 + 10.0 * y as f32,
                            300.0 + 15.0 * y as f32,
                        ],
                        [2.0, 2.0],
                    ),
                )
            })
        })
        .collect();
    let fit = estimate_atlas_projection(&rects, bounds).unwrap();
    let mut marks = Vec::new();
    let grid = [100, 0];
    paint_search_guide(
        &mut marks,
        Some(fit.project(grid)),
        bounds,
        24,
        "Mageblood",
        grid,
    );
    assert!(
        marks
            .iter()
            .any(|mark| matches!(mark, Mark::Line { from, to, .. } if to[0] < from[0]))
    );
    marks.clear();
    paint_search_guide(&mut marks, None, bounds, 24, "Mageblood", grid);
    assert!(
        marks
            .iter()
            .any(|mark| matches!(mark, Mark::Label { text, .. } if text.contains("Mageblood")))
    );
    let collinear = rects.into_iter().filter(|(grid, _)| grid[1] == 0).collect();
    assert!(estimate_atlas_projection(&collinear, bounds).is_none());
}

#[test]
fn route_recovers_with_loaded_links_and_reuses_the_plan_during_panning() {
    let start = [1, 0];
    let target = [2, 0];
    let session = WorldSession {
        state: 1,
        area: 2,
        hash: 3,
    };
    let panel = Panel::fixture();
    let now = Instant::now();
    let settings = AtlasSettings::default();
    let snapshot = |edges| Snapshot {
        edges: Some(edges),
        unread_nodes: 0,
        nodes: vec![Node {
            widget: Widget {
                address: 1,
                index: 0,
            },
            grid: start,
            id: "Map".into(),
            name: "Map".into(),
            biome: 0,
            state: State::Accessible,
            badges: Vec::new(),
            badge_widgets: Vec::new(),
            recruit_row: None,
            content_labels: Vec::new(),
            tokens: Vec::new(),
        }],
    };
    let mut cache = Cache::new(session, panel, now, snapshot(Vec::new()), None);

    assert!(cache.ensure_prepared(&settings, Language::En));
    assert!(cache.prepared.as_ref().unwrap().segments.is_empty());

    let mut running = snapshot(vec![[start, target]]);
    running.nodes[0].state = State::Locked;
    assert!(Routes::build(&running).path(target, 1).is_none());
    mark_running_map(&mut running, "Map", &BTreeSet::from([start]));
    assert_eq!(running.nodes[0].state, State::InProgress);
    assert_eq!(
        Routes::build(&running).path(target, 1),
        Some(vec![start, target])
    );

    let mut cache = Cache::new(
        session,
        panel,
        now,
        snapshot(vec![[start, target]]),
        Some(cache),
    );

    assert!(cache.ensure_prepared(&settings, Language::En));
    assert_eq!(cache.routes.path(target, 1), Some(vec![start, target]));
    for _ in 0..400 {
        assert!(!cache.ensure_prepared(&settings, Language::En));
    }
    let mut refreshed = Cache::new(
        session,
        panel,
        now + Duration::from_secs(60),
        snapshot(vec![[start, target]]),
        Some(cache),
    );
    assert!(!refreshed.ensure_prepared(&settings, Language::En));
    assert_eq!(refreshed.changed_at, now);
    assert_eq!(refreshed.confirmed_at, now + Duration::from_secs(60));
    let mut failed = snapshot(Vec::new());
    failed.edges = None;
    let failed = Cache::new(
        session,
        panel,
        now + Duration::from_secs(61),
        failed,
        Some(refreshed),
    );
    assert_eq!(failed.snapshot.nodes.len(), 1);
    assert!(failed.routes.path(target, 1).is_none());
}

#[test]
fn shared_route_geometry_keeps_the_first_path_color_and_waypoints() {
    let nodes = [[0, 0], [1, 0], [2, 0], [1, 1]];
    let mut prepared = Prepared::default();
    prepared.add_path(&nodes[..3], GUIDE_COLOR, false);
    prepared.add_path(&[nodes[0], nodes[1], nodes[3]], ENTRY, false);
    assert_eq!(prepared.segments.len(), 3);
    assert_eq!(prepared.segments[&[nodes[0], nodes[1]]], GUIDE_COLOR);
    assert_eq!(prepared.waypoints.len(), 4);
    assert_eq!(prepared.waypoints[&nodes[1]].0, GUIDE_COLOR);
    assert!(route_chevron([0, 0], [100, 0], 3).is_some());
    assert!(route_chevron([0, 0], [12, 0], 3).is_none());
}

#[test]
fn intermediate_maps_bridge_filtered_routes_and_can_be_hidden_without_hiding_targets() {
    let mut settings = AtlasSettings {
        only_selected_categories: true,
        ..AtlasSettings::default()
    };
    assert!(show_map(&settings, false, false, true));
    assert!(!show_map(&settings, true, false, false));
    settings.hide_intermediate_maps = true;
    assert!(!show_map(&settings, true, false, true));
    assert!(show_map(&settings, true, true, true));
    settings.only_selected_categories = false;
    assert!(!show_map(&settings, true, false, true));
    assert!(show_map(&settings, true, false, false));
}

#[test]
fn selected_categories_use_route_priority() {
    let mut settings = AtlasSettings::default();
    settings.groups = ["Disabled", "First", "Second"]
        .into_iter()
        .map(|name| {
            let mut group = settings.custom_group(name.into());
            group.maps.push("Dunes".into());
            group
        })
        .collect();
    let node = Node {
        widget: Widget {
            address: 0,
            index: 0,
        },
        grid: [0, 0],
        id: "Dunes".into(),
        name: "Dunes".into(),
        biome: 0,
        state: State::Accessible,
        badges: vec![],
        badge_widgets: vec![],
        recruit_row: None,
        content_labels: vec![],
        tokens: vec![],
    };
    let name = normalize(&node.name);
    let matches = |_, group: &Group| {
        matches_group(group, &group_targets(group), &[&name], false, false, false)
    };
    assert!(first_category(&settings, true, matches).is_none());
    settings.groups[1].route = true;
    settings.groups[2].route = true;
    assert_eq!(
        first_category(&settings, true, matches).unwrap().name,
        "First"
    );
    assert_eq!(
        first_category(&settings, false, matches).unwrap().name,
        "Disabled"
    );
}

#[test]
fn content_override_changes_only_the_configured_badge_fields() {
    let tag = Tag {
        id: 100,
        name: "Powerful Map Boss".into(),
        raw: 100,
        abbreviation: "B",
        glyph: Some(crate::atlas_revealer::Glyph::Boss),
    };
    let draw = |override_json| {
        let mut marks = Vec::new();
        let mut settings = AtlasSettings::default();
        settings
            .content
            .insert(100, serde_json::from_value(override_json).unwrap());
        paint_content(
            &mut marks,
            1,
            std::slice::from_ref(&tag),
            Some(0),
            [100, 100],
            12,
            1.0,
            [255; 4],
            &settings,
            Language::En,
        );
        marks
    };
    let marks = draw(serde_json::json!({"background": [10, 20, 30, 40]}));
    assert!(
        matches!(&marks[0], Mark::Label { text, background: Some([10, 20, 30, 40]), .. } if text == "B")
    );
    let marks = draw(serde_json::json!({"show": false}));
    assert!(matches!(marks.as_slice(), [Mark::Label { text, .. }] if text == "Powerful Map Boss"));
}

#[test]
fn badge_counts_distinguish_unknown_links_from_zero_in_both_languages() {
    let bounds = Bounds {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };
    let rects = BTreeMap::from([([-92, 48], ([50., 50.], [80., 80.]))]);
    let settings = AtlasSettings {
        show_counts: true,
        hide_locked: false,
        ..Default::default()
    };
    for (edges, count) in [(Some(vec![]), "0"), (None, "?")] {
        let mut cache = canal_cache();
        cache.snapshot.edges = edges;
        for language in [Language::En, Language::Ru] {
            let plan = cache.prepare(&settings, language);
            let frame = cache.paint(bounds, &settings, language, &rects, &plan);
            let expected = format!(
                "{}: {count}  {}: 0",
                language.text("Связи", "Links"),
                language.text("Бейджи", "Badges")
            );
            assert!(
                frame
                    .marks
                    .iter()
                    .any(|m| matches!(m, Mark::Label { text, .. } if text == &expected)),
                "missing {expected}"
            );
        }
    }
}

#[test]
fn unconfirmed_snapshot_expires_without_forgetting_search_history() {
    let cache = canal_cache();
    let confirmed = cache.confirmed_at;
    let mut scene = Scene::default();
    scene.history.observe(&cache);
    scene.cache = Some(cache);
    scene.expire_unconfirmed(confirmed + Duration::from_millis(300));
    assert!(scene.cache.is_some());
    scene.expire_unconfirmed(confirmed + Duration::from_secs(2));
    assert!(scene.cache.is_none());
    assert!(!scene.history.maps.is_empty());
}

#[test]
fn expired_atlas_waits_for_a_new_plan_without_losing_the_selected_color() {
    let cache = canal_cache();
    let now = cache.confirmed_at;
    let (session, panel) = (cache.session, cache.panel);
    let path = [[1, 1], [2, 2], [3, 3]];
    let mut scene = Scene::default();
    scene.enter_panel(session, panel);
    scene.cache = Some(cache);
    scene.ritual.selection.replace(Some(chain_plan(&path)));
    scene.toggle_path(&path);
    let color = scene.selection().paths[path.as_slice()];

    // Nothing samples the Atlas while prices are on top or focus is elsewhere.
    scene.expire_unconfirmed(now + Duration::from_secs(30));
    assert!(scene.cache.is_none());
    assert!(
        scene
            .selection()
            .planner
            .as_ref()
            .is_some_and(|p| !p.ready && p.paths.is_empty())
    );
    assert_eq!(scene.selection().paths.get(path.as_slice()), Some(&color));
    let later = now + Duration::from_secs(31);
    assert_eq!(
        scene.without_panel(PanelState::Loading, session, later),
        PanelState::Loading
    );
    scene.enter_panel(session, panel);
    scene.ritual.selection.replace(Some(chain_plan(&path[1..])));
    assert_eq!(scene.selection().paths.get(&path[1..]), Some(&color));
    for (world, next) in [
        (
            WorldSession {
                hash: session.hash + 1,
                ..session
            },
            panel,
        ),
        (session, {
            let mut p = panel;
            p.address += 1;
            p
        }),
        (session, {
            let mut p = panel;
            p.world_ui += 1;
            p
        }),
    ] {
        scene.enter_panel(session, panel);
        scene.cache = Some(canal_cache());
        scene.ritual.selection.replace(Some(chain_plan(&path)));
        scene.toggle_path(&path);
        scene.expire_unconfirmed(later);
        assert!(scene.selection().paths.contains_key(path.as_slice()));
        scene.enter_panel(world, next);
        assert!(scene.selection().paths.is_empty() && scene.selection().planner.is_none());
    }
}

#[test]
fn unavailable_panel_holds_a_fresh_visit_without_projecting_old_widgets() {
    let cache = canal_cache();
    let (session, now) = (cache.session, cache.confirmed_at);
    let mut scene = Scene::default();
    scene.history.observe(&cache);
    scene.cache = Some(cache);
    scene
        .ritual
        .selection
        .replace(Some(Arc::new(ritual::Planner::default())));
    assert_eq!(
        scene.without_panel(PanelState::Unavailable, session, now),
        PanelState::Loading
    );
    assert!(scene.ritual.selection.planner.is_some());
    assert_eq!(
        scene.without_panel(
            PanelState::Unavailable,
            session,
            now + Duration::from_secs(2)
        ),
        PanelState::Unavailable
    );
    assert!(scene.ritual.selection.planner.is_none());
    assert!(scene.cache.is_none());
    assert!(scene.history.maps.contains_key(&[-92, 48]));
    scene.cache = Some(canal_cache());
    assert_eq!(
        scene.without_panel(PanelState::Closed, session, now),
        PanelState::Closed
    );
    assert!(scene.cache.is_none());
    scene.cache = Some(canal_cache());
    assert_eq!(
        scene.without_panel(
            PanelState::Unavailable,
            WorldSession {
                hash: 99,
                ..session
            },
            now
        ),
        PanelState::Unavailable
    );
    assert!(scene.cache.is_none());
}
