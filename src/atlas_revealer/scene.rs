use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::{Duration, Instant},
};

use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};

use crate::{
    game::{Game, Session},
    overlay::Bounds,
    settings::Language,
    settings_window::Editor,
};

use super::{
    Frame, Glyph, Mark, Screen,
    content::{Tag, display_tags, tags},
    journal::{Discovery, RouteStatus},
    metadata::{is_arbiter, stock_name},
    reader::{Grid, NodeGeometry, Panel, Projection, Rect, Snapshot, State},
    ritual::{self, Live, Planner},
    routes::{Routes, group_targets, matches_group, matches_search, normalize, path_color, query},
    settings::{AtlasSettings, Group, GroupKind, Rgba},
};

const OUTLINE: Rgba = [18, 18, 18, 255];
const HIDEOUT_COLOR: Rgba = [255, 213, 137, 255];
const ENTRY: Rgba = [179, 226, 151, 255];

#[derive(Default)]
pub struct Scene {
    cache: Option<Cache>,
    history: SearchHistory,
    ritual: Option<Live>,
    planner: Option<Arc<Planner>>,
    last_ritual: Option<Instant>,
    preview: Option<(Grid, BTreeMap<Grid, [Option<usize>; 2]>)>,
    picture: Option<Picture>,
    hideout_projection: Option<(Session, usize, Bounds, [f64; 2], AtlasProjection)>,
    hideout_paths: (u64, BTreeMap<Grid, Vec<Grid>>),
    map_starts: (u64, Option<Session>, BTreeSet<Grid>),
    snapshot_job: Option<SnapshotJob>,
    last_request: Option<(Session, Panel, Instant)>,
}

pub enum FrameUpdate {
    Draw(Frame),
    Unchanged,
}

#[derive(PartialEq)]
struct Picture {
    snapshot: Instant,
    hideout_targets: Vec<Grid>,
    bounds: Bounds,
    anchors: [Option<Rect>; 4],
    projection: Option<Projection>,
    cursor: Option<Screen>,
}

type SnapshotJob = (
    Session,
    Panel,
    Instant,
    std::thread::JoinHandle<Option<Snapshot>>,
);

struct RememberedMap {
    id: String,
    name: String,
    terms: Vec<String>,
    biome: u8,
    state: State,
}

#[derive(Default)]
struct SearchHistory {
    owner: Option<(Session, u64)>,
    maps: BTreeMap<Grid, RememberedMap>,
}

impl SearchHistory {
    fn observe(&mut self, cache: &Cache, binding: u64) {
        let owner = (cache.session, binding);
        if self.owner != Some(owner) {
            self.maps.clear();
            self.owner = Some(owner);
        }
        // Never retain widget pointers, screen positions or edges after a panel closes.
        for (node, tags) in cache.snapshot.nodes.iter().zip(&cache.content) {
            if node.id.is_empty() || node.name.is_empty() {
                continue;
            }
            if self.maps.len() >= 65536 && !self.maps.contains_key(&node.grid) {
                continue;
            }
            let mut terms: Vec<_> = display_tags(tags, false).map(|t| t.name.clone()).collect();
            terms.extend(node.content_labels.iter().cloned());
            if let Some(stock) = stock_name(&node.id) {
                terms.push(stock.to_owned());
            }
            if let Some(reward) = &node.reward {
                terms.extend([reward.label(), reward.key(), reward.id.clone()]);
            }
            self.maps.insert(
                node.grid,
                RememberedMap {
                    id: node.id.clone(),
                    name: node.name.clone(),
                    terms,
                    biome: node.biome,
                    state: node.state,
                },
            );
        }
    }

    fn missing(&self, cache: &Cache, settings: &AtlasSettings) -> Vec<Grid> {
        let terms = query(&settings.search);
        let filtered = settings.biome_filter.contains(&true);
        self.maps
            .iter()
            .filter_map(|(&grid, m)| {
                if cache.states.contains_key(&grid)
                    || (settings.hide_completed && m.state == State::Completed)
                    || (settings.hide_locked && m.state == State::Locked)
                    || (filtered && settings.biome_filter.get(m.biome as usize) != Some(&true))
                {
                    return None;
                }
                (matches_search(&terms, &m.name, &m.terms)
                    || matches_search(&terms, &m.id, &[])
                    || terms
                        .iter()
                        .any(|term| super::settings::biome_matches(m.biome, term)))
                .then_some(grid)
            })
            .collect()
    }
}

struct Cache {
    session: Session,
    panel: Panel,
    snapshot: Snapshot,
    routes: Routes,
    content: Vec<Vec<Tag>>,
    changed_at: Instant,
    prepared: Option<Prepared>,
    geometry: Vec<Option<NodeGeometry>>,
    geometry_bounds: Option<Bounds>,
    journal_binding: Option<u64>,
    states: BTreeMap<Grid, State>,
    player_hideouts: BTreeSet<Grid>,
}

#[cfg(feature = "diagnostics")]
pub(super) fn replay(snapshot: Snapshot, settings: &AtlasSettings, lang: Language) {
    // No Game handle or projection: captured widgets have no process addresses.
    let session = Session {
        state: 0,
        area: 0,
        hash: 0,
        render: 0,
    };
    let cache = Cache::new(session, Panel::fixture(), Instant::now(), snapshot, None);
    let prepared = cache.prepare(settings, lang, &[]);
    let count = prepared.maps.iter().filter(|m| m.visible).count();
    println!(
        "Nodes {}, unique {}, edges {}, ships {}, matching {}",
        cache.snapshot.nodes.len(),
        cache.states.len(),
        cache.snapshot.edges.len(),
        cache.snapshot.ships.len(),
        count
    );
    for axis in 0..2 {
        let coords = cache.states.keys().map(|g| g[axis]);
        println!(
            "{} {}..={}",
            ["X", "Y"][axis],
            coords.clone().min().unwrap(),
            coords.max().unwrap()
        );
    }
    for n in discoveries(&cache.snapshot) {
        println!(
            "Hideout {:?} {} {} {:?}",
            n.grid,
            n.name,
            n.reward.label(),
            cache.route_status(n.grid)
        );
    }
}

#[cfg(feature = "diagnostics")]
pub(super) fn probe_frame(
    game: &Game,
    session: Session,
    panel: Panel,
    bounds: Bounds,
    snapshot: Snapshot,
    settings: &AtlasSettings,
    lang: Language,
) -> Frame {
    let mut cache = Cache::new(session, panel, Instant::now(), snapshot, None);
    let projection = Projection::new(game, panel, bounds);
    let rects = cache.project(
        game,
        bounds,
        projection.as_ref(),
        &cache.anchors(game, bounds, projection.as_ref()),
    );
    let prepared = cache.prepare(settings, lang, &[]);
    let mut counts = BTreeMap::<u8, usize>::new();
    let mut visible = BTreeMap::<u8, usize>::new();
    for n in &cache.snapshot.nodes {
        *counts.entry(n.biome).or_default() += 1;
    }
    for item in &prepared.maps {
        let n = &cache.snapshot.nodes[item.index];
        if item.visible {
            *visible.entry(n.biome).or_default() += 1;
        }
    }
    println!("Biomes loaded {counts:?}, matching {visible:?}");
    let frame = cache.paint(game, bounds, None, settings, lang, &rects, &prepared);
    // Replay a partial reload against an in-memory journal, never the active profile.
    let target = discoveries(&cache.snapshot).next();
    if let Some(target) = target {
        let mut history = SearchHistory::default();
        history.observe(&cache, 0);
        let mut journal = super::journal::Journal::default();
        journal.connection(true);
        journal.observe_maps(
            discoveries(&cache.snapshot),
            &map_anchors(&cache.snapshot),
            |grid| cache.route_status(grid),
        );
        journal.edit_discovery(super::journal::DiscoveryAction::Route(target.grid, true));
        journal.connection(true);
        cache.snapshot.nodes.retain(|node| node.reward.is_none());
        cache.states.remove(&target.grid);
        journal.observe_maps([], &map_anchors(&cache.snapshot), |_| RouteStatus::Unloaded);
        let search = AtlasSettings {
            search: target.reward.id,
            ..AtlasSettings::default()
        };
        println!(
            "Replay without reward nodes: {:?} pin={}, search={}",
            target.grid,
            journal.routes().contains(&target.grid),
            history.missing(&cache, &search).contains(&target.grid)
        );
    }
    frame
}

impl Drop for Scene {
    fn drop(&mut self) {
        if let Some((_, _, _, job)) = self.snapshot_job.take() {
            let _ = job.join();
        }
        #[cfg(feature = "diagnostics")]
        super::perf::flush();
    }
}

impl Scene {
    #[cfg(feature = "diagnostics")]
    pub fn diagnostics(&self, session: Session) -> Option<serde_json::Value> {
        use serde_json::json;
        let cache = self
            .cache
            .as_ref()
            .filter(|cache| cache.session == session)?;
        Some(json!({
            "panel_children": cache.panel.count,
            "nodes": cache.snapshot.nodes.len(),
            "edges": cache.snapshot.edges.len(),
            "ships": cache.snapshot.ships.len(),
            "projected": self.picture.as_ref().map(|picture| picture.anchors.iter().flatten().count()),
            "ritual_paths": self.planner.as_ref().map(|planner| planner.paths.len()),
            "sample": cache.snapshot.nodes.iter().filter(|node| !node.id.is_empty()).take(128).map(|node| json!({
                "grid": node.grid, "id": node.id, "name": node.name, "state": format!("{:?}", node.state),
                "badges": node.badges, "labels": node.content_labels,
                "reward": node.reward.as_ref().map(|reward| json!({"id": reward.id, "name": reward.name, "quantity": reward.quantity})),
            })).collect::<Vec<_>>(),
        }))
    }

    pub fn clear(&mut self) {
        self.cache = None;
        self.hideout_projection = None;
        self.last_request = None;
        self.invalidate_picture();
        self.reset_ritual();
    }

    pub fn invalidate_settings(&mut self) {
        if let Some(cache) = &mut self.cache {
            cache.prepared = None;
        }
        self.invalidate_picture();
    }

    pub fn invalidate_picture(&mut self) {
        self.picture = None;
    }

    pub(crate) fn refresh_snapshot(
        &mut self,
        game: &Arc<Game>,
        session: Session,
        now: Instant,
        editor: &Editor,
        foreground: bool,
    ) -> Option<Panel> {
        let Some(panel) = Panel::find(game, session) else {
            #[cfg(feature = "diagnostics")]
            if self.cache.is_some() {
                crate::bug_reports::event("atlas", serde_json::json!({"state": "panel_closed"}));
            }
            self.clear();
            return None;
        };
        if self
            .cache
            .as_ref()
            .is_none_or(|cache| cache.panel.address != panel.address || cache.session != session)
        {
            self.reset_ritual();
            editor.set_ritual(None);
        }

        if self
            .snapshot_job
            .as_ref()
            .is_some_and(|(_, _, _, job)| job.is_finished())
        {
            let (job_session, job_panel, requested, job) = self.snapshot_job.take().unwrap();
            let snapshot = job.join().ok().flatten();
            if let Some(mut snapshot) = snapshot
                && self.last_request == Some((job_session, job_panel, requested))
                && job_session == session
                && panel.contains_snapshot(job_panel)
                && game.is_current(session)
            {
                let binding = editor.hideout_binding().0;
                if self.map_starts.0 != binding {
                    self.map_starts = (binding, None, BTreeSet::new());
                }
                if let Some(area) = game.area(session).filter(|area| !area.hub) {
                    mark_running_map(&mut snapshot, &area.code, &self.map_starts.2);
                }
                if self.map_starts.1 != Some(session)
                    || snapshot
                        .nodes
                        .iter()
                        .any(|node| node.state == State::InProgress)
                {
                    self.map_starts.1 = Some(session);
                    self.map_starts.2 = snapshot
                        .nodes
                        .iter()
                        .filter(|node| matches!(node.state, State::Accessible | State::InProgress))
                        .map(|node| node.grid)
                        .collect();
                } else {
                    self.map_starts.2.extend(
                        snapshot
                            .nodes
                            .iter()
                            .filter(|node| node.state == State::Accessible)
                            .map(|node| node.grid),
                    );
                }
                self.cache = Some(Cache::new(session, panel, now, snapshot, self.cache.take()));
                #[cfg(feature = "diagnostics")]
                crate::bug_reports::event(
                    "atlas",
                    serde_json::json!({
                        "panel_children": panel.count, "instance": session.hash,
                        "nodes": self.cache.as_ref().map(|cache| cache.snapshot.nodes.len())
                    }),
                );
            }
        }
        if self.snapshot_job.is_none()
            && self
                .last_request
                .is_none_or(|(last_session, last_panel, at)| {
                    last_session != session
                        || last_panel != panel
                        || (foreground && now.duration_since(at) >= Duration::from_millis(275))
                        || (self.cache.is_none()
                            && now.duration_since(at) >= Duration::from_secs(2))
                })
        {
            self.last_request = Some((session, panel, now));
            let game = Arc::clone(game);
            self.snapshot_job = Some((
                session,
                panel,
                now,
                std::thread::spawn(move || {
                    if !game.is_current(session) {
                        return None;
                    }
                    let snapshot = Snapshot::read(&game, panel)?;
                    (game.is_current(session)
                        && Panel::find(&game, session)
                            .is_some_and(|current| current.contains_snapshot(panel)))
                    .then_some(snapshot)
                }),
            ));
        }

        if let Some(cache) = self
            .cache
            .as_mut()
            .filter(|cache| cache.session == session && cache.panel.address == panel.address)
        {
            let (binding, _) = editor.hideout_binding();
            if cache.journal_binding != Some(binding) {
                self.history.observe(cache, binding);
                cache.prepared = None;
                let maps = map_anchors(&cache.snapshot);
                editor.update_hideouts(binding, discoveries(&cache.snapshot), &maps, |grid| {
                    cache.route_status(grid)
                });
                cache.journal_binding = Some(binding);
            }
        }
        Some(panel)
    }

    pub fn frame(
        &mut self,
        game: &Arc<Game>,
        session: Session,
        bounds: Bounds,
        settings: &AtlasSettings,
        lang: Language,
        now: Instant,
        editor: &Editor,
    ) -> Option<FrameUpdate> {
        if !settings.enabled {
            self.clear();
            return None;
        }
        let panel = self.refresh_snapshot(game, session, now, editor, true)?;
        let Some(cache) = self
            .cache
            .as_mut()
            .filter(|cache| cache.session == session && cache.panel.address == panel.address)
        else {
            editor.clear_live_hideouts();
            let mut frame = Frame::default();
            let mut placed = Vec::new();
            for (grid, name) in editor.hideout_route_names() {
                let font = (bounds.height / 48).clamp(24, 34);
                paint_hideout_guide(
                    &mut frame.marks,
                    None,
                    bounds,
                    font,
                    &mut placed,
                    &name,
                    grid,
                );
            }
            return Some(FrameUpdate::Draw(frame));
        };
        let (binding, targets) = editor.hideout_binding();
        if self.hideout_paths.0 != binding {
            self.hideout_paths = (binding, BTreeMap::new());
        }
        let cursor = cursor(bounds);
        let ritual_active =
            (settings.predict_ritual || settings.ritual_planner) && panel.ritual(game);
        #[cfg(feature = "diagnostics")]
        let probe = super::perf::read_scope("camera_sample");
        let projection = Projection::new(game, panel, bounds);
        let picture = Picture {
            snapshot: cache.changed_at,
            hideout_targets: targets.clone(),
            bounds,
            anchors: cache.anchors(game, bounds, projection.as_ref()),
            projection,
            cursor: if settings.show_leylines && !cache.snapshot.ships.is_empty() {
                cursor
            } else {
                None
            },
        };
        #[cfg(feature = "diagnostics")]
        drop(probe);
        if !ritual_active && self.last_ritual.is_none() && self.picture.as_ref() == Some(&picture) {
            return Some(FrameUpdate::Unchanged);
        }

        let rects = cache.project(game, bounds, picture.projection.as_ref(), &picture.anchors);
        if cache.ensure_prepared(settings, lang, &targets) {
            let paths = &mut self.hideout_paths.1;
            paths.retain(|grid, _| targets.contains(grid));
            let prepared = cache.prepared.as_ref().unwrap();
            if prepared.searching
                && targets.is_empty()
                && !prepared.maps.iter().any(|item| item.visible)
            {
                let missing = self.history.missing(cache, settings);
                cache.prepared.as_mut().unwrap().remembered = missing;
            }
            let prepared = cache.prepared.as_mut().unwrap();
            for &grid in &targets {
                if cache.states.get(&grid) == Some(&State::Completed) {
                    paths.remove(&grid);
                } else if let Some(path) = cache.routes.path(grid, u16::MAX) {
                    paths.insert(grid, path);
                } else if let Some(path) = paths.get(&grid) {
                    prepared.restore_loaded_hideout_segments(path, &cache.routes);
                }
            }
        }
        let mut frame = cache.paint(
            game,
            bounds,
            cursor,
            settings,
            lang,
            &rects,
            cache.prepared.as_ref().unwrap(),
        );
        let remembered = &cache.prepared.as_ref().unwrap().remembered;
        if !remembered.is_empty() {
            let fit = estimate_atlas_projection(&rects, bounds);
            let distance = |grid: Grid| {
                fit.map_or(0.0, |f| {
                    let [x, y] = f.project(grid);
                    (x - f64::from(bounds.width) / 2.).hypot(y - f64::from(bounds.height) / 2.)
                })
            };
            if let Some(&grid) = remembered
                .iter()
                .min_by(|&&a, &&b| distance(a).total_cmp(&distance(b)))
            {
                let name = &self.history.maps[&grid].name;
                let prefix = lang.text("Из памяти", "Remembered");
                let mut label = format!("{prefix} · {name}");
                if fit.is_some() {
                    label.push_str(&format!(" [{}, {}]", grid[0], grid[1]));
                }
                paint_hideout_guide(
                    &mut frame.marks,
                    fit.map(|f| f.project(grid)),
                    bounds,
                    (bounds.height / 56).clamp(16, 28),
                    &mut Vec::new(),
                    &label,
                    grid,
                );
            }
        }
        let missing: Vec<_> = targets
            .iter()
            .copied()
            .filter(|grid| {
                rects
                    .get(grid)
                    .and_then(|rect| center(*rect))
                    .is_none_or(|[x, y]| {
                        !(0..bounds.width).contains(&x) || !(0..bounds.height).contains(&y)
                    })
            })
            .collect();
        if !targets.is_empty() {
            let names = editor.hideout_route_names();
            let origin = picture.projection.as_ref().map(Projection::camera_origin);
            let live = estimate_atlas_projection(&rects, bounds);
            if let (Some(origin), Some(fit)) = (origin, live) {
                self.hideout_projection = Some((session, panel.address, bounds, origin, fit));
            }
            let previous = self
                .hideout_projection
                .filter(|(owner, address, size, _, _)| {
                    *owner == session && *address == panel.address && *size == bounds
                });
            let font = (bounds.height / 48).clamp(24, 34);
            let mut placed = Vec::new();
            for grid in missing {
                let Some(name) = names.get(&grid) else {
                    continue;
                };
                let point = live
                    .map(|fit| fit.project(grid))
                    .or_else(|| {
                        rects
                            .get(&grid)
                            .and_then(|rect| center(*rect))
                            .map(|at| at.map(f64::from))
                    })
                    .or_else(|| {
                        let (_, _, _, old_origin, fit) = previous?;
                        let point = fit.project(grid);
                        let now = origin.unwrap_or(old_origin);
                        Some(std::array::from_fn(|i| point[i] + now[i] - old_origin[i]))
                    });
                paint_hideout_guide(
                    &mut frame.marks,
                    point,
                    bounds,
                    font,
                    &mut placed,
                    name,
                    grid,
                );
            }
        }
        self.picture = Some(picture);
        if ritual_active {
            if self
                .last_ritual
                .is_none_or(|last| now.duration_since(last) >= Duration::from_millis(150))
            {
                self.last_ritual = Some(now);
                let updated = Live::read(game, panel, &cache.snapshot.nodes);
                if updated != self.ritual {
                    self.ritual = updated;
                    self.preview = None;
                    self.planner = None;
                }
            }
            if settings.ritual_planner && self.planner.is_none() {
                self.planner = Some(Arc::new(
                    self.ritual
                        .as_ref()
                        .map_or_else(Planner::default, |live| live.plan(&cache.snapshot.nodes)),
                ));
            } else if !settings.ritual_planner {
                self.planner = None;
            }
            editor.set_ritual(self.planner.clone());
            if let Some(live) = &self.ritual {
                let hover = cursor
                    .filter(|_| settings.predict_ritual)
                    .and_then(|cursor| {
                        cache
                            .snapshot
                            .nodes
                            .iter()
                            .filter(|node| node.state == State::Accessible)
                            .find(|node| {
                                rects
                                    .get(&node.grid)
                                    .is_some_and(|&rect| contains(rect, cursor))
                            })
                            .map(|node| node.grid)
                    });
                if let Some(start) = hover {
                    if self.preview.as_ref().is_none_or(|(grid, _)| *grid != start) {
                        self.preview = Some((start, live.preview(start)));
                    }
                } else {
                    self.preview = None;
                }
                cache.paint_ritual(
                    &rects,
                    bounds,
                    settings,
                    self.preview.as_ref().map(|(_, preview)| preview),
                    self.planner.as_deref(),
                    &editor.ritual().1,
                    &mut frame.marks,
                );
            }
        } else {
            self.reset_ritual();
            editor.set_ritual(None);
        }
        game.is_current(session).then_some(FrameUpdate::Draw(frame))
    }

    fn reset_ritual(&mut self) {
        self.ritual = None;
        self.planner = None;
        self.last_ritual = None;
        self.preview = None;
    }
}

fn mark_running_map(snapshot: &mut Snapshot, code: &str, previous_starts: &BTreeSet<Grid>) {
    let mut candidates = snapshot.nodes.iter_mut().filter(|node| {
        node.state != State::Completed
            && node.id.eq_ignore_ascii_case(code)
            && previous_starts.contains(&node.grid)
    });
    if let Some(node) = candidates.next()
        && candidates.next().is_none()
    {
        node.state = State::InProgress;
    }
}

impl Cache {
    fn new(
        session: Session,
        panel: Panel,
        read_at: Instant,
        snapshot: Snapshot,
        previous: Option<Self>,
    ) -> Self {
        let previous =
            previous.filter(|old| old.session == session && old.panel.address == panel.address);
        let (routes, geometry, geometry_bounds) = if let Some(mut old) = previous {
            let same_topology = Routes::same_topology(&old.snapshot, &snapshot);
            if same_topology
                && old.snapshot.nodes == snapshot.nodes
                && old.snapshot.ships == snapshot.ships
            {
                old.panel = panel;
                old.snapshot = snapshot;
                return old;
            }
            let old_geometry: BTreeMap<_, _> = old
                .snapshot
                .nodes
                .iter()
                .zip(old.geometry)
                .filter_map(|(node, geometry)| Some(((node.grid, node.widget.address), geometry?)))
                .collect();
            let geometry = snapshot
                .nodes
                .iter()
                .map(|node| old_geometry.get(&(node.grid, node.widget.address)).copied())
                .collect();
            let routes = if same_topology {
                old.routes
            } else {
                Routes::build(&snapshot)
            };
            (routes, geometry, old.geometry_bounds)
        } else {
            (Routes::build(&snapshot), Vec::new(), None)
        };
        let content = snapshot.nodes.iter().map(tags).collect();
        let player_hideouts = snapshot
            .nodes
            .iter()
            .filter(|n| n.id == super::rewards::PLAYER_HIDEOUT || n.reward.is_some())
            .map(|n| n.grid)
            .collect();
        let states = snapshot
            .nodes
            .iter()
            .map(|node| (node.grid, node.state))
            .collect();
        Self {
            session,
            panel,
            changed_at: read_at,
            snapshot,
            routes,
            content,
            states,
            player_hideouts,
            prepared: None,
            geometry,
            geometry_bounds,
            journal_binding: None,
        }
    }

    fn route_status(&self, grid: Grid) -> RouteStatus {
        if self.states.contains_key(&grid) && !self.player_hideouts.contains(&grid) {
            return RouteStatus::Replaced;
        }
        match (self.states.get(&grid), self.routes.distance(grid)) {
            (Some(State::Completed), _) => RouteStatus::Completed,
            (_, Some(0)) => RouteStatus::Accessible,
            (_, Some(hops)) => RouteStatus::Route(hops),
            (Some(_), None) => RouteStatus::NoPath,
            (None, None) => RouteStatus::Unloaded,
        }
    }

    fn anchor_indices(&self) -> [usize; 4] {
        let len = self.snapshot.nodes.len();
        [0, len / 3, len * 2 / 3, len.saturating_sub(1)]
    }

    fn anchors(
        &self,
        game: &Game,
        bounds: Bounds,
        projection: Option<&Projection>,
    ) -> [Option<Rect>; 4] {
        self.anchor_indices().map(|index| {
            let widget = self.snapshot.nodes.get(index)?.widget;
            match projection {
                Some(projection) => projection.rect(game, widget),
                None => widget.rect(game, bounds),
            }
        })
    }

    fn project(
        &mut self,
        game: &Game,
        bounds: Bounds,
        projection: Option<&Projection>,
        anchors: &[Option<Rect>; 4],
    ) -> BTreeMap<Grid, Rect> {
        #[cfg(feature = "diagnostics")]
        let _perf = super::perf::read_scope("project");
        if let Some(projection) = projection {
            let mut verified = 0;
            let valid = self.geometry_bounds == Some(bounds)
                && self
                    .anchor_indices()
                    .into_iter()
                    .zip(anchors)
                    .all(|(index, actual)| {
                        let predicted = self
                            .geometry
                            .get(index)
                            .copied()
                            .flatten()
                            .map(|geometry| projection.project(geometry));
                        match (predicted, actual) {
                            (Some((p, size)), Some((q, measured))) => {
                                verified += 1;
                                [
                                    p[0] - q[0],
                                    p[1] - q[1],
                                    size[0] - measured[0],
                                    size[1] - measured[1],
                                ]
                                .into_iter()
                                .all(|delta| delta.abs() < 0.5)
                            }
                            (Some(_), None) => false,
                            _ => true,
                        }
                    })
                && verified >= 3;
            self.geometry.resize(self.snapshot.nodes.len(), None);
            for (geometry, node) in self.geometry.iter_mut().zip(&self.snapshot.nodes) {
                if !valid || geometry.is_none() {
                    *geometry = projection.geometry(game, node.widget);
                }
            }
            self.geometry_bounds = Some(bounds);
            return self
                .snapshot
                .nodes
                .iter()
                .zip(&self.geometry)
                .filter_map(|(node, geometry)| {
                    let rect = geometry
                        .map(|geometry| projection.project(geometry))
                        .or_else(|| projection.rect(game, node.widget))?;
                    Some((node.grid, rect))
                })
                .collect();
        }
        self.snapshot
            .nodes
            .iter()
            .filter_map(|node| Some((node.grid, node.widget.rect(game, bounds)?)))
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_ritual(
        &self,
        rects: &BTreeMap<Grid, Rect>,
        bounds: Bounds,
        settings: &AtlasSettings,
        preview: Option<&BTreeMap<Grid, [Option<usize>; 2]>>,
        plan: Option<&Planner>,
        selected: &BTreeMap<Vec<Grid>, usize>,
        marks: &mut Vec<Mark>,
    ) {
        if preview.is_none_or(BTreeMap::is_empty) && selected.is_empty() {
            return;
        }
        let scale = (settings.scale
            * (bounds.width as f32 / settings.base_size[0])
                .min(bounds.height as f32 / settings.base_size[1]))
        .clamp(0.5, 4.0);
        let font = width(20.0, scale);
        let start = [bounds.width / 2, bounds.height / 2];
        let min_ray = (bounds.width.min(bounds.height) as f32 * 0.7).powi(2);
        let mut required: BTreeSet<_> = selected.keys().flatten().copied().collect();
        required.extend(preview.into_iter().flat_map(|p| p.keys().copied()));
        let centers: BTreeMap<_, _> = self
            .snapshot
            .nodes
            .iter()
            .filter(|node| required.contains(&node.grid))
            .filter_map(|node| Some((node.grid, center(*rects.get(&node.grid)?)?)))
            .collect();
        for (grid, rewards) in preview.into_iter().flatten() {
            if let Some(&[x, y]) = centers.get(grid) {
                for (i, &reward) in rewards.iter().flatten().enumerate() {
                    marks.push(label(
                        [
                            x,
                            y - font - width(18.0, scale) - i as i32 * line_height(font),
                        ],
                        ritual::reward_name(reward).into(),
                        font,
                        [64, 255, 89, 255],
                        None,
                    ));
                }
            }
        }
        if let Some(plan) = plan {
            for chain in plan
                .paths
                .iter()
                .filter(|chain| selected.contains_key(&chain.grid))
            {
                let color = ritual::COLORS[selected[&chain.grid]];
                let Some(&at) = centers.get(&chain.grid[0]) else {
                    continue;
                };
                let thickness = width(2.5, scale).max(2);
                let distance = (at[0] - start[0]) as f32;
                let delta = (at[1] - start[1]) as f32;
                if distance * distance + delta * delta >= min_ray {
                    marks.push(Mark::Line {
                        from: start,
                        to: at,
                        color,
                        width: thickness,
                    });
                }
                for radius in [width(16.0, scale), width(20.0, scale)] {
                    marks.push(Mark::Dot {
                        at,
                        color: [0, 0, 0, 0],
                        radius,
                        outline: Some(color),
                    });
                }

                for (edge, rewards) in chain.grid.windows(2).zip(&chain.rewards) {
                    let Some(&to) = centers.get(&edge[1]) else {
                        continue;
                    };
                    if let Some(&from) = centers.get(&edge[0])
                        && segment_visible(from, to, bounds)
                    {
                        marks.push(Mark::Line {
                            from,
                            to,
                            color: OUTLINE,
                            width: thickness + 3,
                        });
                        marks.push(Mark::Line {
                            from,
                            to,
                            color,
                            width: thickness,
                        });
                    }
                    let text = rewards
                        .iter()
                        .flatten()
                        .map(|&reward| ritual::reward_name(reward))
                        .collect::<Vec<_>>()
                        .join(" + ");
                    if !text.is_empty() {
                        marks.push(Mark::Label {
                            at: [to[0], to[1] - line_height(font)],
                            text,
                            font,
                            foreground: [238, 238, 238, 255],
                            background: Some(OUTLINE),
                            border: None,
                        });
                    }
                }
            }
        }
    }

    fn ensure_prepared(
        &mut self,
        settings: &AtlasSettings,
        lang: Language,
        targets: &[Grid],
    ) -> bool {
        if self
            .prepared
            .as_ref()
            .is_some_and(|prepared| prepared.targets == targets)
        {
            return false;
        }
        self.prepared = Some(self.prepare(settings, lang, targets));
        true
    }

    fn prepare(&self, settings: &AtlasSettings, lang: Language, targets: &[Grid]) -> Prepared {
        #[cfg(feature = "diagnostics")]
        let _perf = super::perf::scope("route_plan");
        let mut prepared = Prepared {
            targets: targets.to_vec(),
            ..Prepared::default()
        };
        for &grid in targets {
            if self.states.get(&grid) != Some(&State::Completed)
                && let Some(path) = self.routes.path(grid, u16::MAX)
            {
                prepared.add_path(&path, HIDEOUT_COLOR, settings.hide_intermediate_maps);
            }
        }
        let query = query(&settings.search);
        let filtered = settings.biome_filter.contains(&true);
        prepared.searching = filtered || !query.is_empty();
        let category_targets: Vec<_> = settings.groups.iter().map(group_targets).collect();
        for (index, (node, tags)) in self.snapshot.nodes.iter().zip(&self.content).enumerate() {
            if filtered && settings.biome_filter.get(node.biome as usize) != Some(&true) {
                continue;
            }
            let linked = self.routes.links.get(&node.grid).map_or(0, Vec::len);
            if node.name.is_empty() && linked == 0 {
                continue;
            }
            let unknown;
            let name = if node.name.is_empty() {
                unknown = format!(
                    "{} [{}]",
                    lang.text("Неизвестная карта", "Unknown Map"),
                    node.widget.index
                );
                &unknown
            } else {
                &node.name
            };
            let mut search_content: Vec<_> = display_tags(tags, false)
                .map(|tag| tag.name.clone())
                .collect();
            search_content.extend(node.content_labels.iter().cloned());
            let stock = stock_name(&node.id).unwrap_or(name);
            let found = query
                .iter()
                .any(|term| super::settings::biome_matches(node.biome, term))
                || matches_search(&query, name, &search_content)
                || (stock != name && matches_search(&query, stock, &[]))
                || matches_search(&query, &node.id, &[])
                || node.reward.as_ref().is_some_and(|reward| {
                    matches_search(&query, &reward.label(), &[])
                        || matches_search(&query, &reward.key(), &[])
                        || matches_search(&query, &reward.id, &[])
                });
            let has = |term: &str| {
                search_content
                    .iter()
                    .any(|tag| tag.to_ascii_lowercase().contains(term))
            };
            let nexus = !is_arbiter(&node.id)
                && (has("corrupted nexus") || (has("corruption") && has("powerful map boss")));
            let names = [normalize(&node.id), normalize(name), normalize(stock)];
            let names = names.each_ref().map(String::as_str);
            let abyssal_depths = tags.iter().any(|tag| tag.name == "Abyssal Depths");
            let quest_content = tags.iter().filter_map(|tag| match tag.name.as_str() {
                "Great Beast" => Some("great beast"),
                "Immured Fury" => Some("immured fury"),
                _ => None,
            });
            let matches = |index: usize, group: &Group| {
                let targets = &category_targets[index];
                if abyssal_depths && group.name == "Abyss" && targets.contains("abyssal depths") {
                    return true;
                }
                if group.name == "Quests"
                    && group.kind == GroupKind::Named
                    && quest_content.clone().any(|name| targets.contains(name))
                {
                    return true;
                }
                matches_group(
                    group,
                    targets,
                    &names,
                    filtered || !query.is_empty(),
                    nexus,
                    has("grand mirror"),
                )
            };
            let selected_group = found
                .then(|| first_category(settings, true, matches))
                .flatten();
            let route = selected_group.filter(|_| node.state != State::Completed);
            let visible_map = found
                && !(settings.hide_completed && node.state == State::Completed)
                && !(settings.hide_locked && node.state == State::Locked && route.is_none());

            if let Some(group) = route
                && !targets.contains(&node.grid)
                && let Some(path) = self.routes.path(node.grid, group.max_hops)
            {
                let color = path_color(group);
                prepared.add_path(&path, color, settings.hide_intermediate_maps);
                if path.len() > 1 {
                    prepared
                        .starts
                        .entry([path[0], path[1]])
                        .or_default()
                        .push((format!("{name} ({})", path.len() - 1), color));
                }
            }
            let group = if settings.only_selected_categories {
                selected_group
            } else {
                first_category(settings, false, matches)
            };
            prepared.maps.push(PreparedMap {
                index,
                name: name.clone(),
                group: group.map(|group| (group.text, group.background)),
                visible: visible_map,
                // A manual search must work even when its route switch is off.
                selected: selected_group.is_some() || (prepared.searching && found),
                vaal: has("vaal beacon"),
                corruption: nexus || has("corruption"),
                ritual: has("ritual"),
            });
        }

        prepared
    }

    fn paint(
        &self,
        game: &Game,
        bounds: Bounds,
        cursor: Option<Screen>,
        settings: &AtlasSettings,
        lang: Language,
        rects: &BTreeMap<Grid, Rect>,
        prepared: &Prepared,
    ) -> Frame {
        #[cfg(feature = "diagnostics")]
        let _perf = super::perf::scope("marks");
        let scale = (settings.scale
            * (bounds.width as f32 / settings.base_size[0])
                .min(bounds.height as f32 / settings.base_size[1]))
        .clamp(0.5, 4.0);
        let font = (20.0 * scale).round() as i32;
        let centers: BTreeMap<_, _> = rects
            .iter()
            .filter_map(|(&grid, &rect)| Some((grid, center(rect)?)))
            .collect();
        let graph_center = |grid| {
            let p = centers.get(&grid)?;
            Some([
                p[0] + (settings.graph_offset[0] * scale).round() as i32,
                p[1] + (settings.graph_offset[1] * scale).round() as i32,
            ])
        };
        let visible = |[x, y]: Screen| {
            x >= -64 && y >= -64 && x <= bounds.width + 64 && y <= bounds.height + 64
        };
        let mut frame = Frame::default();
        let mut paths = Vec::new();
        let mut dots = Vec::new();
        let mut labels = Vec::new();

        if settings.show_graph && !settings.only_selected_categories {
            for &[from, to] in &self.snapshot.edges {
                if let (Some(from), Some(to)) = (graph_center(from), graph_center(to))
                    && segment_visible(from, to, bounds)
                {
                    frame.marks.push(Mark::Line {
                        from,
                        to,
                        color: settings.graph_color,
                        width: width(2.5, scale),
                    });
                }
            }
        }
        self.paint_ships(
            game,
            bounds,
            cursor,
            &centers,
            &graph_center,
            settings,
            scale,
            &mut frame.marks,
            &mut labels,
        );
        let border_color = |name: &str, default| {
            settings
                .groups
                .iter()
                .find(|group| group.name == name)
                .map_or(default, path_color)
        };

        let thickness = width(settings.path_thickness, scale).max(2);
        let mut chevrons = Vec::new();
        for (&[from, to], &color) in &prepared.segments {
            if let (Some(from), Some(to)) = (graph_center(from), graph_center(to))
                && route_segment_visible(from, to, bounds)
            {
                frame.marks.push(Mark::Line {
                    from,
                    to,
                    color: OUTLINE,
                    width: thickness + 3,
                });
                paths.push(Mark::Line {
                    from,
                    to,
                    color,
                    width: thickness,
                });
                if let Some([left, tip, right]) = route_chevron(from, to, thickness) {
                    chevrons.push(Mark::Line {
                        from: left,
                        to: tip,
                        color,
                        width: thickness,
                    });
                    chevrons.push(Mark::Line {
                        from: tip,
                        to: right,
                        color,
                        width: thickness,
                    });
                }
            }
        }
        paths.extend(chevrons);
        for (&grid, &(color, radius)) in &prepared.waypoints {
            if let Some(at) = graph_center(grid).filter(|&at| visible(at)) {
                dots.push(Mark::Waypoint {
                    at,
                    color,
                    radius: (thickness + radius).max(6),
                });
            }
        }
        for item in &prepared.maps {
            let node = &self.snapshot.nodes[item.index];
            let tags = &self.content[item.index];
            let Some(&mid) = centers.get(&node.grid).filter(|&&p| visible(p)) else {
                continue;
            };
            let name = &item.name;

            if !show_map(
                settings,
                item.visible,
                item.selected,
                prepared.intermediate.contains(&node.grid),
            ) {
                continue;
            }
            let (foreground, background) =
                item.group.unwrap_or((settings.text, settings.background));
            let tint = |mut color: Rgba| {
                if node.state == State::Completed {
                    color[3] = (u16::from(color[3]) * 2 / 5) as u8;
                }
                color
            };
            let biome = settings
                .biomes
                .get(node.biome as usize)
                .filter(|biome| biome.show)
                .map(|biome| biome.color);
            let border = if item.vaal {
                Some([255, 214, 0, 255])
            } else if item.corruption {
                Some(border_color("Corrupted Nexus", [115, 0, 0, 255]))
            } else if item.ritual {
                Some(border_color("Ritual", [64, 0, 245, 255]))
            } else {
                biome
            };
            let at = [
                mid[0] + settings.nudge[0].round() as i32,
                mid[1] + settings.nudge[1].round() as i32,
            ];
            labels.push(Mark::Label {
                at,
                text: name.clone(),
                font,
                foreground,
                background: Some(tint(background)),
                border: border
                    .filter(|_| settings.show_border)
                    .map(|color| (tint(color), width(settings.border_thickness, scale))),
            });
            if settings.show_index {
                labels.push(label(
                    [at[0] - (name.chars().count() as i32 + 2) * font / 4, at[1]],
                    node.widget.index.to_string(),
                    font,
                    foreground,
                    Some(OUTLINE),
                ));
            }
            paint_content(
                &mut labels,
                node.badge_widgets.len(),
                tags,
                self.routes.links.get(&node.grid).map_or(0, Vec::len),
                at,
                font,
                scale,
                foreground,
                settings,
                lang,
            );
        }

        if prepared.searching && prepared.targets.is_empty() {
            self.guide_search(prepared, &centers, rects, bounds, &mut labels);
        }
        for node in &self.snapshot.nodes {
            if node.reward.is_none() && !prepared.targets.contains(&node.grid) {
                continue;
            }
            let Some(&mid) = centers.get(&node.grid) else {
                continue;
            };
            let tracked = prepared.targets.contains(&node.grid);
            let on_screen =
                (0..bounds.width).contains(&mid[0]) && (0..bounds.height).contains(&mid[1]);
            if tracked && on_screen {
                let at = mid;
                dots.push(Mark::Waypoint {
                    at,
                    color: HIDEOUT_COLOR,
                    radius: width(11.0, scale).max(10),
                });
                labels.push(label(
                    [at[0], at[1] - line_height(font)],
                    format!("{} [{}, {}]", node.name, node.grid[0], node.grid[1]),
                    font,
                    HIDEOUT_COLOR,
                    Some(OUTLINE),
                ));
            }
            if on_screen
                && settings.show_hideout_rewards
                && let Some(reward) = &node.reward
                && settings.hideout_rules.show(reward)
            {
                let at = [
                    mid[0],
                    mid[1] - line_height(font) * if tracked { 2 } else { 1 },
                ];
                labels.push(label(
                    at,
                    reward.label(),
                    font,
                    settings.text,
                    Some(OUTLINE),
                ));
            }
        }
        frame.marks.extend(paths);
        frame.marks.extend(dots);
        frame.marks.extend(labels);
        for (&[from, to], names) in &prepared.starts {
            if let (Some(from), Some(to)) = (graph_center(from), graph_center(to)) {
                let x = (from[0] + to[0]) / 2;
                let y = (from[1] + to[1]) / 2 - (names.len() as i32 - 1) * line_height(font) / 2;
                for (i, (text, color)) in names.iter().enumerate() {
                    let at = [x, y + i as i32 * line_height(font)];
                    if visible(at) {
                        frame
                            .marks
                            .push(label(at, text.clone(), font, *color, Some(OUTLINE)));
                    }
                }
            }
        }

        frame
    }

    fn guide_search(
        &self,
        prepared: &Prepared,
        centers: &BTreeMap<Grid, Screen>,
        rects: &BTreeMap<Grid, Rect>,
        bounds: Bounds,
        marks: &mut Vec<Mark>,
    ) {
        let mut nearest = None;
        let mut count = 0;
        let mut distance = f64::INFINITY;
        let fit = estimate_atlas_projection(rects, bounds);
        for item in prepared.maps.iter().filter(|item| item.visible) {
            let grid = self.snapshot.nodes[item.index].grid;
            let actual = centers.get(&grid).copied();
            if actual.is_some_and(|[x, y]| {
                (0..bounds.width).contains(&x) && (0..bounds.height).contains(&y)
            }) {
                return;
            }
            count += 1;
            let point = fit
                .map(|f| f.project(grid))
                .or_else(|| actual.map(|at| at.map(f64::from)));
            let d = point.map_or(f64::INFINITY, |[x, y]| {
                (x - f64::from(bounds.width) / 2.).hypot(y - f64::from(bounds.height) / 2.)
            });
            if nearest.is_none() || d < distance {
                distance = d;
                nearest = Some((grid, item, point));
            }
        }
        if let Some((grid, item, point)) = nearest {
            let name = if point.is_some() {
                format!("{} [{}, {}] · {count}", item.name, grid[0], grid[1])
            } else {
                format!("{} · {count}", item.name)
            };
            paint_hideout_guide(
                marks,
                point,
                bounds,
                (bounds.height / 56).clamp(16, 28),
                &mut Vec::new(),
                &name,
                grid,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_ships(
        &self,
        game: &Game,
        bounds: Bounds,
        mouse: Option<Screen>,
        centers: &BTreeMap<Grid, Screen>,
        graph_center: &impl Fn(Grid) -> Option<Screen>,
        settings: &AtlasSettings,
        scale: f32,
        marks: &mut Vec<Mark>,
        labels: &mut Vec<Mark>,
    ) {
        if !settings.show_fog_ships && !settings.show_leylines {
            return;
        }
        let visible =
            |[x, y]: Screen| (0..bounds.width).contains(&x) && (0..bounds.height).contains(&y);
        let mut hovered = self
            .snapshot
            .ships
            .iter()
            .filter(|ship| ship.visible)
            .find_map(|ship| {
                let rect = ship.widget.rect(game, bounds)?;
                contains(rect, mouse?).then_some(chunk(ship.grid))
            });
        if settings.show_fog_ships {
            let size = width(settings.ship_size, scale);
            let panel = (super::reader::Widget {
                address: self.panel.address,
                index: 0,
            })
            .rect(game, bounds);
            let ships = self
                .snapshot
                .ships
                .iter()
                .map(|ship| (ship.grid, ship.visible));
            for (region, at) in fog_markers(ships, centers) {
                if visible(at) && panel.is_some_and(|rect| contains(rect, at)) {
                    labels.push(Mark::Icon {
                        at,
                        radius: (size / 2).max(4),
                        glyph: Glyph::Ship,
                    });
                    if hovered.is_none()
                        && mouse.is_some_and(|[x, y]| {
                            (x - at[0]).abs() <= size / 2 && (y - at[1]).abs() <= size / 2
                        })
                    {
                        hovered = Some(region);
                    }
                }
            }
        }
        if let Some(region) = hovered.filter(|_| settings.show_leylines) {
            let points = centers
                .keys()
                .filter(|&&grid| chunk(grid) == region)
                .filter_map(|&grid| Some((grid, graph_center(grid)?)))
                .collect();
            paint_leylines(
                &points,
                &self.snapshot.edges,
                bounds,
                visible,
                settings.leyline_color,
                settings.leyline_thickness * scale,
                marks,
            );
        }
    }
}

#[derive(Default)]
struct Prepared {
    searching: bool,
    remembered: Vec<Grid>,
    targets: Vec<Grid>,
    segments: BTreeMap<[Grid; 2], Rgba>,
    waypoints: BTreeMap<Grid, (Rgba, i32)>,
    intermediate: BTreeSet<Grid>,
    starts: BTreeMap<[Grid; 2], Vec<(String, Rgba)>>,
    maps: Vec<PreparedMap>,
}

struct PreparedMap {
    index: usize,
    name: String,
    group: Option<(Rgba, Rgba)>,
    visible: bool,
    selected: bool,
    vaal: bool,
    corruption: bool,
    ritual: bool,
}

impl Prepared {
    fn restore_loaded_hideout_segments(&mut self, path: &[Grid], routes: &Routes) {
        for edge in path.windows(2) {
            if routes
                .links
                .get(&edge[0])
                .is_some_and(|links| links.contains(&edge[1]))
            {
                self.segments.insert([edge[0], edge[1]], HIDEOUT_COLOR);
            }
        }
    }

    fn add_path(&mut self, path: &[Grid], color: Rgba, hide_intermediate: bool) {
        let Some((&target, steps)) = path.split_last() else {
            return;
        };
        self.intermediate.extend(steps.iter().copied());
        for edge in path.windows(2) {
            self.segments.entry([edge[0], edge[1]]).or_insert(color);
        }
        for (index, &grid) in path.iter().enumerate() {
            if !hide_intermediate || grid == target {
                let start = index == 0;
                let marker = (
                    if start { ENTRY } else { color },
                    if grid == target {
                        5
                    } else if start {
                        4
                    } else {
                        2
                    },
                );
                self.waypoints
                    .entry(grid)
                    .and_modify(|previous| previous.1 = previous.1.max(marker.1))
                    .or_insert(marker);
            }
        }
    }
}

fn segment_visible(a: Screen, b: Screen, bounds: Bounds) -> bool {
    a[0].min(b[0]) <= bounds.width + 64
        && a[0].max(b[0]) >= -64
        && a[1].min(b[1]) <= bounds.height + 64
        && a[1].max(b[1]) >= -64
}

fn route_segment_visible(from: Screen, to: Screen, bounds: Bounds) -> bool {
    [from, to]
        .into_iter()
        .any(|[x, y]| (0..bounds.width).contains(&x) && (0..bounds.height).contains(&y))
}

fn route_chevron(from: Screen, to: Screen, width: i32) -> Option<[Screen; 3]> {
    let [dx, dy] = [to[0] - from[0], to[1] - from[1]].map(|value| value as f32);
    let len = dx.hypot(dy);
    if len < (48 + width * 4) as f32 {
        return None;
    }
    let size = (width + 4).min(12) as f32;
    let [along_x, along_y] = [dx * size / len, dy * size / len];
    let [mid_x, mid_y] = [(from[0] + to[0]) / 2, (from[1] + to[1]) / 2];
    let left = [
        mid_x - (along_x + along_y).round() as i32,
        mid_y - (along_y - along_x).round() as i32,
    ];
    let right = [
        mid_x - (along_x - along_y).round() as i32,
        mid_y - (along_y + along_x).round() as i32,
    ];
    Some([left, [mid_x, mid_y], right])
}

fn map_anchors(snapshot: &Snapshot) -> BTreeMap<Grid, &str> {
    snapshot
        .nodes
        .iter()
        .filter(|node| {
            node.id.starts_with("Map")
                && !node.id.contains("Hideout")
                && !node.id.starts_with("MapUnique")
        })
        .map(|node| (node.grid, node.id.as_str()))
        .collect()
}

fn discoveries(snapshot: &Snapshot) -> impl Iterator<Item = Discovery> + '_ {
    snapshot.nodes.iter().filter_map(|node| {
        Some(Discovery {
            grid: node.grid,
            name: node.name.clone(),
            reward: node.reward.clone()?,
        })
    })
}

fn show_map(settings: &AtlasSettings, visible: bool, selected: bool, intermediate: bool) -> bool {
    if visible && selected {
        return true;
    }
    if intermediate && settings.hide_intermediate_maps {
        return false;
    }
    if settings.only_selected_categories {
        intermediate
    } else {
        visible
    }
}

fn first_category(
    settings: &AtlasSettings,
    selected_only: bool,
    matches: impl Fn(usize, &Group) -> bool,
) -> Option<&Group> {
    settings
        .groups
        .iter()
        .enumerate()
        .find(|(index, group)| (!selected_only || group.route) && matches(*index, group))
        .map(|(_, group)| group)
}

fn paint_leylines(
    region: &BTreeMap<Grid, Screen>,
    edges: &[[Grid; 2]],
    bounds: Bounds,
    visible: impl Fn(Screen) -> bool,
    color: Rgba,
    thickness: f32,
    marks: &mut Vec<Mark>,
) {
    let thickness = thickness.max(1.0);
    for &[from, to] in edges {
        if let (Some(&from), Some(&to)) = (region.get(&from), region.get(&to))
            && segment_visible(from, to, bounds)
        {
            marks.push(Mark::Line {
                from,
                to,
                color,
                width: thickness.round() as i32,
            });
        }
    }
    marks.extend(
        region
            .values()
            .copied()
            .filter(|&point| visible(point))
            .map(|at| Mark::Dot {
                at,
                color,
                radius: (thickness * 0.9).round().max(2.0) as i32,
                outline: None,
            }),
    );
}

fn chunk([x, y]: Grid) -> Grid {
    [x.div_euclid(16), y.div_euclid(16)]
}

fn fog_markers(
    ships: impl IntoIterator<Item = (Grid, bool)>,
    centers: &BTreeMap<Grid, Screen>,
) -> BTreeMap<Grid, Screen> {
    let ships: Vec<_> = ships.into_iter().collect();
    let visible: BTreeSet<_> = ships
        .iter()
        .filter(|(_, visible)| *visible)
        .map(|&(grid, _)| chunk(grid))
        .collect();
    let mut markers = BTreeMap::new();
    for (grid, shown) in ships {
        let region = chunk(grid);
        if shown || visible.contains(&region) || markers.contains_key(&region) {
            continue;
        }
        let at = centers.get(&grid).or_else(|| {
            centers
                .iter()
                .filter(|(neighbor, _)| chunk(**neighbor) == region)
                .min_by_key(|(neighbor, _)| {
                    u64::from(neighbor[0].abs_diff(grid[0]))
                        + u64::from(neighbor[1].abs_diff(grid[1]))
                })
                .map(|(_, at)| at)
        });
        if let Some(&at) = at {
            markers.insert(region, at);
        }
    }
    markers
}

#[allow(clippy::too_many_arguments)]
fn paint_content(
    marks: &mut Vec<Mark>,
    badge_count: usize,
    tags: &[Tag],
    linked: usize,
    at: Screen,
    font: i32,
    scale: f32,
    foreground: Rgba,
    config: &AtlasSettings,
    lang: Language,
) {
    let mut seen = BTreeSet::new();
    let tags: Vec<_> = display_tags(tags, config.debug_content)
        .filter(|tag| config.debug_content || seen.insert(tag.name.as_str()))
        .collect();
    let mut y = at[1] + line_height(font);
    if config.show_badges {
        let badges: Vec<_> = tags
            .iter()
            .filter_map(|tag| {
                let style = config.content.get(&tag.id);
                if style.and_then(|style| style.show) == Some(false) {
                    return None;
                }
                let text = style
                    .and_then(|style| style.abbreviation.as_deref())
                    .filter(|text| !text.is_empty())
                    .unwrap_or(tag.abbreviation);
                (!text.is_empty()).then_some((text, style))
            })
            .collect();
        let spacing = font * 3 / 2;
        let x = at[0] - (badges.len() as i32 - 1) * spacing / 2;
        if !badges.is_empty() {
            for (i, (text, style)) in badges.into_iter().enumerate() {
                marks.push(label(
                    [x + i as i32 * spacing, y],
                    text.into(),
                    font,
                    style.and_then(|style| style.text).unwrap_or(foreground),
                    Some(
                        style
                            .and_then(|style| style.background)
                            .unwrap_or([34, 50, 66, 235]),
                    ),
                ));
            }
            y += line_height(font);
        }
    }
    if config.show_counts {
        let text = format!(
            "{}: {linked}  {}: {}",
            lang.text("Связи", "Links"),
            lang.text("Бейджи", "Badges"),
            badge_count
        );
        marks.push(label([at[0], y], text, font, foreground, None));
        y += line_height(font);
    }
    if !config.show_content {
        return;
    }
    if config.show_icons {
        let mut seen = BTreeSet::new();
        let icons: Vec<_> = tags
            .iter()
            .filter_map(|tag| tag.glyph.filter(|&glyph| seen.insert(glyph)))
            .collect();
        let size = width(config.icon_size, scale);
        let x = at[0] - (icons.len() as i32 - 1) * size / 2;
        for (index, glyph) in icons.into_iter().enumerate() {
            marks.push(Mark::Icon {
                at: [x + index as i32 * size, at[1] - (size + font) / 2 - 2],
                radius: (size * 2 / 5).max(3),
                glyph,
            });
        }
    }
    for tag in tags {
        let text = if tag.name.is_empty() {
            format!("0x{:08X}", tag.raw)
        } else if config.debug_content && tag.raw != 0 {
            format!("{} [0x{:08X}]", tag.name, tag.raw)
        } else {
            tag.name.clone()
        };
        marks.push(label([at[0], y], text, font, foreground, None));
        y += line_height(font);
    }
}

#[derive(Clone, Copy)]
struct AtlasProjection {
    mean: [f64; 4],
    axes: [[f64; 2]; 2],
}

impl AtlasProjection {
    fn project(self, grid: Grid) -> [f64; 2] {
        std::array::from_fn(|i| {
            self.mean[i + 2]
                + self.axes[i][0] * (f64::from(grid[0]) - self.mean[0])
                + self.axes[i][1] * (f64::from(grid[1]) - self.mean[1])
        })
    }
}

fn estimate_atlas_projection(
    rects: &BTreeMap<Grid, Rect>,
    bounds: Bounds,
) -> Option<AtlasProjection> {
    let mut anchors: Vec<_> = rects
        .iter()
        .filter_map(|(&grid, &rect)| {
            let [x, y] = center(rect)?;
            (rect.1[0] > 0.0 && (rect.1[0] - rect.1[1]).abs() < rect.1[0] * 0.2).then_some([
                f64::from(grid[0]),
                f64::from(grid[1]),
                f64::from(x),
                f64::from(y),
            ])
        })
        .collect();
    if anchors.len() < 6 {
        return None;
    }
    if anchors.len() > 96 {
        let distance = |p: &[f64; 4]| {
            (p[2] - f64::from(bounds.width) / 2.0).powi(2)
                + (p[3] - f64::from(bounds.height) / 2.0).powi(2)
        };
        anchors.select_nth_unstable_by(96, |a, b| distance(a).total_cmp(&distance(b)));
        anchors.truncate(96);
    }
    let initial = fit_atlas_axes(&anchors)?;
    // Nodes are scattered around their grid coordinates, and some widget centers are outliers.
    let retained = (anchors.len() * 3 / 4).max(6);
    if retained < anchors.len() {
        let residual = |p: &[f64; 4]| {
            let at = initial.project([p[0] as i32, p[1] as i32]);
            (at[0] - p[2]).hypot(at[1] - p[3])
        };
        anchors.select_nth_unstable_by(retained, |a, b| residual(a).total_cmp(&residual(b)));
        anchors.truncate(retained);
    }
    fit_atlas_axes(&anchors).or(Some(initial))
}

fn fit_atlas_axes(anchors: &[[f64; 4]]) -> Option<AtlasProjection> {
    let count = anchors.len() as f64;
    let mean: [f64; 4] =
        std::array::from_fn(|i| anchors.iter().map(|anchor| anchor[i]).sum::<f64>() / count);
    // Fit the local axes from screen observations so pan, zoom and axis orientation come from the client.
    let covariance = |a: usize, b: usize| {
        anchors
            .iter()
            .map(|p| (p[a] - mean[a]) * (p[b] - mean[b]))
            .sum::<f64>()
    };
    let (xx, xy, yy) = (covariance(0, 0), covariance(0, 1), covariance(1, 1));
    let determinant = xx * yy - xy * xy;
    if determinant <= (xx * yy * 0.02).max(0.0) {
        return None;
    }
    let axes: [[f64; 2]; 2] = [2, 3].map(|i| {
        let (x, y) = (covariance(0, i), covariance(1, i));
        [
            (yy * x - xy * y) / determinant,
            (xx * y - xy * x) / determinant,
        ]
    });
    let pitch = axes[0][0]
        .hypot(axes[1][0])
        .min(axes[0][1].hypot(axes[1][1]));
    if pitch < 1.0
        || (axes[0][0] * axes[1][1] - axes[0][1] * axes[1][0]).abs() < pitch * pitch * 0.1
    {
        return None;
    }
    Some(AtlasProjection { mean, axes })
}

fn paint_hideout_guide(
    marks: &mut Vec<Mark>,
    point: Option<[f64; 2]>,
    bounds: Bounds,
    font: i32,
    placed: &mut Vec<Screen>,
    name: &str,
    grid: Grid,
) {
    let center = [bounds.width, bounds.height].map(|size| f64::from(size) / 2.0);
    let at = if let Some(point) = point {
        let delta: [f64; 2] = std::array::from_fn(|i| point[i] - center[i]);
        let length = delta[0].hypot(delta[1]);
        let padding = [f64::from(font * 6), f64::from(font * 4)];
        let ratio = (0..2)
            .filter(|&i| delta[i] != 0.0)
            .map(|i| (center[i] - padding[i]).max(1.0) / delta[i].abs())
            .fold(1.0, f64::min);
        let mut at: Screen = std::array::from_fn(|i| (center[i] + delta[i] * ratio).round() as i32);
        let step = if at[1] > bounds.height / 2 {
            -font * 2
        } else {
            font * 2
        };
        while placed
            .iter()
            .any(|other| (at[0] - other[0]).abs() < font * 7 && (at[1] - other[1]).abs() < font * 2)
        {
            at[1] += step;
        }
        if length >= f64::from(font) {
            let [x, y] = delta.map(|v| v / length * f64::from(font));
            let tip = [at[0] + x.round() as i32, at[1] + y.round() as i32];
            for (color, width) in [(OUTLINE, 11), (HIDEOUT_COLOR, 6)] {
                for side in [-0.65, 0.65] {
                    marks.push(Mark::Line {
                        from: [
                            at[0] + (-y * side).round() as i32,
                            at[1] + (x * side).round() as i32,
                        ],
                        to: tip,
                        color,
                        width,
                    });
                }
            }
        } else {
            marks.push(Mark::Waypoint {
                at,
                radius: 12,
                color: HIDEOUT_COLOR,
            });
        }
        at
    } else {
        [
            bounds.width / 2,
            font * 7 + placed.len() as i32 * line_height(font),
        ]
    };
    placed.push(at);
    marks.push(Mark::Label {
        at: [at[0], (at[1] - font * 2).max(font)],
        text: if point.is_some() {
            name.to_owned()
        } else {
            format!("{name} [{}, {}]", grid[0], grid[1])
        },
        font,
        foreground: HIDEOUT_COLOR,
        background: Some(OUTLINE),
        border: Some((HIDEOUT_COLOR, 1)),
    });
}
fn center((position, size): Rect) -> Option<Screen> {
    let xy = [position[0] + size[0] * 0.5, position[1] + size[1] * 0.5];
    xy.iter()
        .all(|&v| v.abs() < 1_000_000.0)
        .then(|| xy.map(|v| v.round() as i32))
}

fn contains((p, size): Rect, [x, y]: Screen) -> bool {
    let [x, y] = [x as f32, y as f32];
    x >= p[0] && y >= p[1] && x <= p[0] + size[0] && y <= p[1] + size[1]
}

fn cursor(bounds: Bounds) -> Option<Screen> {
    let mut p = POINT { x: 0, y: 0 };
    (unsafe { GetCursorPos(&mut p) } != 0).then_some([p.x - bounds.x, p.y - bounds.y])
}

fn width(value: f32, scale: f32) -> i32 {
    (value * scale).round().max(1.0) as i32
}

fn line_height(font: i32) -> i32 {
    font * 5 / 4 + 5
}

fn label(at: Screen, text: String, font: i32, foreground: Rgba, background: Option<Rgba>) -> Mark {
    Mark::Label {
        at,
        text,
        font,
        foreground,
        background,
        border: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atlas_revealer::reader::{Node, Widget};

    #[test]
    fn manual_search_finds_distant_rewards_without_turning_on_category_routes() {
        let node = Node {
            widget: Widget {
                address: 0,
                index: 8,
            },
            grid: [-92, 48],
            id: "PlayerAtlasHideout".into(),
            name: "Canal Hideout".into(),
            biome: 0,
            state: State::Locked,
            badges: vec![],
            badge_widgets: vec![],
            content_labels: vec![],
            tokens: vec![],
            reward: Some(super::super::rewards::Reward::new(
                "CurrencyModValuesx5".into(),
                Some("5x Divine Orb".into()),
            )),
        };
        let snapshot = Snapshot {
            nodes: vec![node],
            edges: vec![],
            ships: vec![],
        };
        let session = Session {
            state: 1,
            area: 2,
            hash: 3,
            render: 4,
        };
        let cache = Cache::new(session, Panel::fixture(), Instant::now(), snapshot, None);
        let settings = AtlasSettings {
            only_selected_categories: true,
            search: "divine orb".into(),
            groups: vec![],
            ..AtlasSettings::default()
        };
        let prepared = cache.prepare(&settings, Language::En, &[]);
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
        assert!(labels.iter().any(
            |m| matches!(m, Mark::Label { text, .. } if text.contains("Canal Hideout [-92, 48]"))
        ));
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
        history.observe(&cache, 1);
        assert!(history.missing(&cache, &settings).is_empty());
        let unloaded = Cache::new(
            session,
            Panel::fixture(),
            Instant::now(),
            Snapshot {
                nodes: vec![],
                edges: vec![],
                ships: vec![],
            },
            None,
        );
        history.observe(&unloaded, 1);
        assert_eq!(history.missing(&unloaded, &settings), [[-92, 48]]);
        history.observe(&unloaded, 2);
        assert!(history.missing(&unloaded, &settings).is_empty());
        let mut settings = settings;
        settings.search.clear();
        settings.biome_filter = super::super::settings::city_biomes();
        let mut cache = cache;
        for biome in 0..16 {
            cache.snapshot.nodes[0].biome = biome;
            let filtered = cache.prepare(&settings, Language::Ru, &[]);
            assert_eq!(
                filtered.maps.iter().any(|m| m.visible && m.selected),
                matches!(biome, 6..=8)
            );
        }
    }

    #[test]
    fn remembered_route_draws_only_links_present_after_returning() {
        let path = [[0, 0], [1, 0], [2, 0]];
        let snapshot = Snapshot {
            nodes: Vec::new(),
            edges: vec![[path[0], path[1]]],
            ships: Vec::new(),
        };
        let mut prepared = Prepared::default();
        prepared.restore_loaded_hideout_segments(&path, &Routes::build(&snapshot));
        assert_eq!(
            prepared.segments.into_keys().collect::<Vec<_>>(),
            vec![[path[0], path[1]]]
        );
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
        paint_hideout_guide(
            &mut marks,
            Some(fit.project(grid)),
            bounds,
            24,
            &mut Vec::new(),
            "Mageblood",
            grid,
        );
        assert!(
            marks
                .iter()
                .any(|mark| matches!(mark, Mark::Line { from, to, .. } if to[0] < from[0]))
        );
        marks.clear();
        paint_hideout_guide(
            &mut marks,
            None,
            bounds,
            24,
            &mut Vec::new(),
            "Mageblood",
            grid,
        );
        assert!(
            marks
                .iter()
                .any(|mark| matches!(mark, Mark::Label { text, .. } if text.contains("Mageblood")))
        );
        let collinear = rects.into_iter().filter(|(grid, _)| grid[1] == 0).collect();
        assert!(estimate_atlas_projection(&collinear, bounds).is_none());
    }

    #[test]
    fn pinned_route_recovers_with_loaded_links_and_reuses_the_plan_during_panning() {
        let start = [1, 0];
        let target = [2, 0];
        let session = Session {
            state: 1,
            area: 2,
            hash: 3,
            render: 4,
        };
        let panel = Panel::fixture();
        let now = Instant::now();
        let settings = AtlasSettings::default();
        let snapshot = |edges| Snapshot {
            edges,
            ships: Vec::new(),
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
                content_labels: Vec::new(),
                tokens: Vec::new(),
                reward: None,
            }],
        };
        let mut cache = Cache::new(session, panel, now, snapshot(Vec::new()), None);
        assert_eq!(cache.route_status(target), RouteStatus::Unloaded);
        assert!(cache.ensure_prepared(&settings, Language::En, &[target]));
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
        assert_eq!(cache.route_status(target), RouteStatus::Route(1));
        assert!(cache.ensure_prepared(&settings, Language::En, &[target]));
        assert_eq!(cache.prepared.as_ref().unwrap().segments.len(), 1);
        for _ in 0..400 {
            assert!(!cache.ensure_prepared(&settings, Language::En, &[target]));
        }
        let mut refreshed = Cache::new(
            session,
            panel,
            now,
            snapshot(vec![[start, target]]),
            Some(cache),
        );
        assert!(!refreshed.ensure_prepared(&settings, Language::En, &[target]));
    }

    #[test]
    fn shared_route_geometry_keeps_the_pinned_path_color_and_waypoints() {
        let nodes = [[0, 0], [1, 0], [2, 0], [1, 1]];
        let mut prepared = Prepared::default();
        prepared.add_path(&nodes[..3], HIDEOUT_COLOR, false);
        prepared.add_path(&[nodes[0], nodes[1], nodes[3]], ENTRY, false);
        assert_eq!(prepared.segments.len(), 3);
        assert_eq!(prepared.segments[&[nodes[0], nodes[1]]], HIDEOUT_COLOR);
        assert_eq!(prepared.waypoints.len(), 4);
        assert_eq!(prepared.waypoints[&nodes[1]].0, HIDEOUT_COLOR);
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
            content_labels: vec![],
            tokens: vec![],
            reward: None,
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
    fn ordinary_map_targets_match_hideout_id_but_exclude_rewards() {
        let reward = super::super::rewards::Reward::new(
            "CurrencyModValuesx5".into(),
            Some("5x Divine Orb".into()),
        );
        let node = Node {
            widget: Widget {
                address: 0,
                index: 0,
            },
            grid: [5, 0],
            id: "PlayerAtlasHideout".into(),
            name: "Canal Hideout".into(),
            biome: 0,
            state: State::Locked,
            badges: vec![],
            badge_widgets: vec![],
            content_labels: vec![],
            tokens: vec![],
            reward: Some(reward),
        };
        let settings = AtlasSettings::default();
        let mut custom = settings.custom_group("Currency".into());
        custom.maps.push("5x Divine Orb".into());
        let names = [normalize(&node.id), normalize(&node.name)];
        let names = names.each_ref().map(String::as_str);
        assert!(!matches_group(
            &custom,
            &group_targets(&custom),
            &names,
            false,
            false,
            false
        ));
        custom.maps.push("  PLAYERATLASHIDEOUT ".into());
        assert!(matches_group(
            &custom,
            &group_targets(&custom),
            &names,
            false,
            false,
            false
        ));
        let snapshot = Snapshot {
            nodes: vec![node],
            edges: vec![],
            ships: vec![],
        };
        let results: Vec<_> = discoveries(&snapshot).collect();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].reward.label(), "Divine Orb ×5");
    }

    #[test]
    fn content_override_changes_only_the_configured_badge_fields() {
        let tag = Tag {
            id: 100,
            name: "Powerful Map Boss".into(),
            raw: 100,
            abbreviation: "B",
            glyph: Some(Glyph::Boss),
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
                0,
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
        assert!(
            matches!(marks.as_slice(), [Mark::Label { text, .. }] if text == "Powerful Map Boss")
        );
    }

    #[test]
    fn hovered_ship_draws_only_its_region_and_keeps_edges_crossing_the_viewport() {
        let origin = [-16, 0];
        let offscreen = [-15, 0];
        let other_region = [-17, 0];
        let left = [-14, 0];
        let points = BTreeMap::from([
            (origin, [10, 10]),
            (offscreen, [200, 10]),
            (left, [-100, 10]),
        ]);
        let mut marks = Vec::new();
        paint_leylines(
            &points,
            &[
                [origin, offscreen],
                [origin, other_region],
                [left, offscreen],
            ],
            Bounds {
                x: 0,
                y: 0,
                width: 100,
                height: 100,
            },
            |[x, _]| (0..100).contains(&x),
            [255; 4],
            10.0,
            &mut marks,
        );
        assert_eq!(
            marks,
            [
                Mark::Line {
                    from: [10, 10],
                    to: [200, 10],
                    color: [255; 4],
                    width: 10
                },
                Mark::Line {
                    from: [-100, 10],
                    to: [200, 10],
                    color: [255; 4],
                    width: 10
                },
                Mark::Dot {
                    at: [10, 10],
                    color: [255; 4],
                    radius: 9,
                    outline: None
                },
            ]
        );
    }

    #[test]
    fn fog_ship_snaps_inside_its_chunk_and_respects_visible_ship() {
        let centers = BTreeMap::from([
            ([-18, 0], [4, 20]),
            ([-15, 0], [12, 20]),
            ([-3, 0], [24, 20]),
            ([3, 0], [36, 20]),
        ]);
        assert_eq!(
            fog_markers(
                [
                    ([-16, 0], false),
                    ([-2, 0], false),
                    ([3, 0], false),
                    ([5, 3], true)
                ],
                &centers
            ),
            BTreeMap::from([([-1, 0], [12, 20])]),
        );
    }
}
