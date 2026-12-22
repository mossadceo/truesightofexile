use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::{Duration, Instant},
};

use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};

use crate::{
    display::Bounds,
    game::{Game, WorldSession},
    settings::Language,
    settings_window::Editor,
};

use super::{
    Frame, Mark, Screen,
    content::{Tag, display_tags, tags},
    metadata::{is_arbiter, stock_name},
    reader::{Grid, NodeGeometry, Panel, Projection, Rect, Snapshot, State},
    ritual::{self, Live, Planner},
    routes::{Routes, group_targets, matches_group, matches_search, normalize, path_color, query},
    settings::{AtlasSettings, Group, GroupKind, Rgba},
};

const OUTLINE: Rgba = [18, 18, 18, 255];
const GUIDE_COLOR: Rgba = [255, 213, 137, 255];
const ENTRY: Rgba = [179, 226, 151, 255];

#[derive(Default)]
enum World {
    #[default]
    Unseen,
    Present,
    AbsentSince(Instant),
}

#[derive(Default)]
pub struct Scene {
    world: World,
    cache: Option<Cache>,
    history: SearchHistory,
    ritual: Option<Live>,
    planner: Option<Arc<Planner>>,
    last_ritual: Option<Instant>,
    preview: Option<(Grid, BTreeMap<Grid, [Option<usize>; 2]>)>,
    picture: Option<Picture>,
    map_starts: (Option<WorldSession>, BTreeSet<Grid>),
    snapshot_job: Option<SnapshotJob>,
    last_request: Option<(WorldSession, Panel, Instant)>,
}

pub enum FrameUpdate {
    Draw(Frame),
    Unchanged,
}

#[derive(PartialEq)]
struct Picture {
    snapshot: Instant,

    bounds: Bounds,
    anchors: [Option<Rect>; 4],
    projection: Option<Projection>,
}

type SnapshotJob = (
    WorldSession,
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
    owner: Option<WorldSession>,
    maps: BTreeMap<Grid, RememberedMap>,
}

impl SearchHistory {
    fn observe(&mut self, cache: &Cache) {
        let owner = cache.session;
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
    session: WorldSession,
    panel: Panel,
    snapshot: Snapshot,
    routes: Routes,
    content: Vec<Vec<Tag>>,
    changed_at: Instant,
    prepared: Option<Prepared>,
    geometry: Vec<Option<NodeGeometry>>,
    geometry_bounds: Option<Bounds>,

    states: BTreeMap<Grid, State>,
}

#[cfg(feature = "diagnostics")]
pub(super) fn replay(snapshot: Snapshot, settings: &AtlasSettings, lang: Language) {
    // No Game handle or projection: captured widgets have no process addresses.
    let session = WorldSession {
        state: 0,
        area: 0,
        hash: 0,
    };
    let cache = Cache::new(session, Panel::fixture(), Instant::now(), snapshot, None);
    let prepared = cache.prepare(settings, lang);
    let count = prepared.maps.iter().filter(|m| m.visible).count();
    println!(
        "Routes {}, segments {}",
        prepared.starts.values().map(Vec::len).sum::<usize>(),
        prepared.segments.len()
    );
    println!(
        "Nodes {}, unique {}, edges {}, matching {}",
        cache.snapshot.nodes.len(),
        cache.states.len(),
        cache.snapshot.edges.len(),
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
}

#[cfg(feature = "diagnostics")]
pub(super) fn probe_frame(
    game: &Game,
    session: WorldSession,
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
    let prepared = cache.prepare(settings, lang);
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
    let frame = cache.paint(bounds, settings, lang, &rects, &prepared);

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
    pub fn diagnostics(&self, session: WorldSession) -> Option<serde_json::Value> {
        use serde_json::json;
        let cache = self
            .cache
            .as_ref()
            .filter(|cache| cache.session == session)?;
        Some(json!({
            "panel_children": cache.panel.count,
            "nodes": cache.snapshot.nodes.len(),
            "edges": cache.snapshot.edges.len(),

            "projected": self.picture.as_ref().map(|picture| picture.anchors.iter().flatten().count()),
            "ritual_paths": self.planner.as_ref().map(|planner| planner.paths.len()),
            "sample": cache.snapshot.nodes.iter().filter(|node| !node.id.is_empty()).take(128).map(|node| json!({
                "grid": node.grid, "id": node.id, "name": node.name, "state": format!("{:?}", node.state),
                "badges": node.badges, "labels": node.content_labels,

            })).collect::<Vec<_>>(),
        }))
    }

    pub fn world_session(
        &mut self,
        game: &Game,
        enabled: bool,
        now: Instant,
    ) -> Option<WorldSession> {
        let session = enabled.then(|| game.world()).flatten();
        self.observe_world(now, session.is_some(), || game.world_unallocated());
        session
    }

    fn observe_world(&mut self, now: Instant, present: bool, unallocated: impl FnOnce() -> bool) {
        if present {
            self.world = World::Present;
        } else if !matches!(self.world, World::Unseen) {
            // A failed session read alone does not establish that the world is gone.
            if !unallocated() {
                self.world = World::Present;
            } else if let World::AbsentSince(start) = self.world {
                if now.duration_since(start) >= Duration::from_millis(800) {
                    self.reset_world();
                }
            } else {
                self.world = World::AbsentSince(now);
            }
        }
    }

    pub fn reset_world(&mut self) {
        self.world = World::Unseen;
        self.clear();
        self.history = SearchHistory::default();
        self.map_starts = Default::default();
    }
    pub fn clear(&mut self) {
        self.cache = None;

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
        session: WorldSession,
        now: Instant,
        editor: &Editor,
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
                if let Some(area) = game.area(session).filter(|area| !area.hub) {
                    mark_running_map(&mut snapshot, &area.code, &self.map_starts.1);
                }
                if self.map_starts.0 != Some(session)
                    || snapshot
                        .nodes
                        .iter()
                        .any(|node| node.state == State::InProgress)
                {
                    self.map_starts.0 = Some(session);
                    self.map_starts.1 = snapshot
                        .nodes
                        .iter()
                        .filter(|node| matches!(node.state, State::Accessible | State::InProgress))
                        .map(|node| node.grid)
                        .collect();
                } else {
                    self.map_starts.1.extend(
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
                        || now.duration_since(at) >= Duration::from_millis(275)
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

        Some(panel)
    }

    pub fn frame(
        &mut self,
        game: &Arc<Game>,
        session: WorldSession,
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
        let panel = self.refresh_snapshot(game, session, now, editor)?;
        let Some(cache) = self
            .cache
            .as_mut()
            .filter(|cache| cache.session == session && cache.panel.address == panel.address)
        else {
            return Some(FrameUpdate::Draw(Frame::default()));
        };

        let cursor = cursor(bounds);
        let ritual_active =
            (settings.predict_ritual || settings.ritual_planner) && panel.ritual(game);
        #[cfg(feature = "diagnostics")]
        let probe = super::perf::read_scope("camera_sample");
        let projection = Projection::new(game, panel, bounds);
        let picture = Picture {
            snapshot: cache.changed_at,

            bounds,
            anchors: cache.anchors(game, bounds, projection.as_ref()),
            projection,
        };
        #[cfg(feature = "diagnostics")]
        drop(probe);
        if !ritual_active && self.last_ritual.is_none() && self.picture.as_ref() == Some(&picture) {
            return Some(FrameUpdate::Unchanged);
        }

        let rects = cache.project(game, bounds, picture.projection.as_ref(), &picture.anchors);
        if cache.ensure_prepared(settings, lang) {
            self.history.observe(cache);
            let prepared = cache.prepared.as_ref().unwrap();
            if prepared.searching && !prepared.maps.iter().any(|item| item.search_match) {
                let missing = self.history.missing(cache, settings);
                cache.prepared.as_mut().unwrap().remembered = missing;
            }
        }
        let mut frame = cache.paint(
            bounds,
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
                paint_search_guide(
                    &mut frame.marks,
                    fit.map(|f| f.project(grid)),
                    bounds,
                    (bounds.height / 56).clamp(16, 28),
                    &label,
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
        session: WorldSession,
        panel: Panel,
        read_at: Instant,
        snapshot: Snapshot,
        previous: Option<Self>,
    ) -> Self {
        let previous =
            previous.filter(|old| old.session == session && old.panel.address == panel.address);
        let (routes, geometry, geometry_bounds) = if let Some(mut old) = previous {
            let same_topology = Routes::same_topology(&old.snapshot, &snapshot);
            if same_topology && old.snapshot.nodes == snapshot.nodes {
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

            prepared: None,
            geometry,
            geometry_bounds,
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

    fn ensure_prepared(&mut self, settings: &AtlasSettings, lang: Language) -> bool {
        if self.prepared.is_some() {
            return false;
        }
        self.prepared = Some(self.prepare(settings, lang));
        true
    }

    fn prepare(&self, settings: &AtlasSettings, lang: Language) -> Prepared {
        #[cfg(feature = "diagnostics")]
        let _perf = super::perf::scope("route_plan");
        let mut prepared = Prepared::default();
        let query = query(&settings.search);
        let filtered = settings.biome_filter.contains(&true);
        prepared.searching = filtered || !query.is_empty();
        let category_targets: Vec<_> = settings.groups.iter().map(group_targets).collect();
        for (index, (node, tags)) in self.snapshot.nodes.iter().zip(&self.content).enumerate() {
            let biome_match =
                !filtered || settings.biome_filter.get(node.biome as usize) == Some(&true);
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
            let recruit_label;
            let recruit = settings.show_recruits && node.id == super::recruits::OUTPOST;
            let name = if recruit {
                let Some(i) = node.recruit_row.and_then(super::recruits::troop) else {
                    continue;
                };
                if node.state == State::Completed || settings.recruit_filter.get(i) != Some(&true) {
                    continue;
                }
                let (ru, en, _) = super::recruits::TROOPS[i];
                search_content.extend([name.clone(), ru.to_owned(), en.to_owned()]);
                recruit_label = format!("{} · {}", lang.text("Наём", "Recruit"), lang.text(ru, en));
                &recruit_label
            } else {
                name
            };
            let stock = stock_name(&node.id).unwrap_or(name);
            let found = query
                .iter()
                .any(|term| super::settings::biome_matches(node.biome, term))
                || matches_search(&query, name, &search_content)
                || (stock != name && matches_search(&query, stock, &[]))
                || matches_search(&query, &node.id, &[]);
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
                if group.kind == GroupKind::Search && !biome_match {
                    return false;
                }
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
            // Explicit category targets remain visible alongside biome results.
            if !recruit && !biome_match && selected_group.is_none() {
                continue;
            }
            let route = selected_group.filter(|_| node.state != State::Completed);
            let visible_map = found
                && !(settings.hide_completed && node.state == State::Completed)
                && !(!recruit
                    && settings.hide_locked
                    && node.state == State::Locked
                    && route.is_none());

            if let Some(group) = route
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
                search_match: visible_map && biome_match && prepared.searching,
                // A manual search must work even when its route switch is off.
                selected: recruit || selected_group.is_some() || (prepared.searching && found),
                vaal: has("vaal beacon"),
                corruption: nexus || has("corruption"),
                ritual: has("ritual"),
            });
        }

        prepared
    }

    fn paint(
        &self,
        bounds: Bounds,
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

        if prepared.searching {
            self.guide_search(prepared, &centers, rects, bounds, &mut labels);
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
        for item in prepared.maps.iter().filter(|item| item.search_match) {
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
            paint_search_guide(
                marks,
                point,
                bounds,
                (bounds.height / 56).clamp(16, 28),
                &name,
                grid,
            );
        }
    }
}

#[derive(Default)]
struct Prepared {
    searching: bool,
    remembered: Vec<Grid>,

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
    search_match: bool,
    selected: bool,
    vaal: bool,
    corruption: bool,
    ritual: bool,
}

impl Prepared {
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

fn paint_search_guide(
    marks: &mut Vec<Mark>,
    point: Option<[f64; 2]>,
    bounds: Bounds,
    font: i32,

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
        let at: Screen = std::array::from_fn(|i| (center[i] + delta[i] * ratio).round() as i32);

        if length >= f64::from(font) {
            let [x, y] = delta.map(|v| v / length * f64::from(font));
            let tip = [at[0] + x.round() as i32, at[1] + y.round() as i32];
            for (color, width) in [(OUTLINE, 11), (GUIDE_COLOR, 6)] {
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
                color: GUIDE_COLOR,
            });
        }
        at
    } else {
        [bounds.width / 2, font * 7]
    };

    marks.push(Mark::Label {
        at: [at[0], (at[1] - font * 2).max(font)],
        text: if point.is_some() {
            name.to_owned()
        } else {
            format!("{name} [{}, {}]", grid[0], grid[1])
        },
        font,
        foreground: GUIDE_COLOR,
        background: Some(OUTLINE),
        border: Some((GUIDE_COLOR, 1)),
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
            edges: vec![],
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
                edges: vec![],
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
    fn panel_close_and_brief_world_loss_preserve_maps_until_continuous_absence() {
        let cache = canal_cache();
        let mut scene = Scene::default();
        let now = Instant::now();
        let at = |ms| now + Duration::from_millis(ms);
        scene.observe_world(now, false, || unreachable!());
        scene.observe_world(now, true, || unreachable!());
        scene.history.observe(&cache);
        scene.map_starts = (Some(cache.session), BTreeSet::from([[-92, 48]]));
        scene.cache = Some(cache);
        scene.clear();
        assert!(scene.cache.is_none());
        assert!(scene.history.maps.contains_key(&[-92, 48]));
        scene.observe_world(now, false, || true);
        scene.observe_world(at(799), false, || true);
        scene.observe_world(at(800), true, || unreachable!());
        scene.observe_world(at(900), false, || true);
        scene.observe_world(at(1700), false, || false);
        scene.observe_world(at(1800), false, || true);
        scene.observe_world(at(2599), false, || true);
        assert!(scene.history.maps.contains_key(&[-92, 48]));
        assert!(scene.map_starts.1.contains(&[-92, 48]));
        scene.observe_world(at(2600), false, || true);
        assert!(scene.history.maps.is_empty());
        assert!(scene.map_starts.1.is_empty());
        scene.observe_world(at(2601), false, || unreachable!());
    }

    #[test]
    fn disconnect_forgets_maps_immediately() {
        let cache = canal_cache();
        let mut scene = Scene::default();
        scene.observe_world(Instant::now(), true, || unreachable!());
        scene.history.observe(&cache);
        scene.map_starts = (Some(cache.session), BTreeSet::from([[-92, 48]]));
        scene.reset_world();
        assert!(scene.history.maps.is_empty());
        assert!(scene.map_starts.1.is_empty());
        scene.observe_world(Instant::now(), false, || unreachable!());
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
        assert!(history.missing(&cache, &settings).is_empty());
        let unloaded = Cache::new(
            session,
            Panel::fixture(),
            Instant::now(),
            Snapshot {
                nodes: vec![],
                edges: vec![],
            },
            None,
        );
        history.observe(&unloaded);
        assert_eq!(history.missing(&unloaded, &settings), [[-92, 48]]);
        let mut next = unloaded;
        next.session.hash += 1;
        history.observe(&next);
        assert!(history.missing(&next, &settings).is_empty());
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
            edges: vec![[[0, 0], [1, 0]], [[0, 0], [2, 0]], [[0, 0], [3, 0]]],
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
            edges,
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
            now,
            snapshot(vec![[start, target]]),
            Some(cache),
        );
        assert!(!refreshed.ensure_prepared(&settings, Language::En));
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
}
