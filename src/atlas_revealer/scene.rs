mod history;
mod paint;
mod plan;
mod projection;
mod snapshots;
#[cfg(test)]
mod tests;
use history::SearchHistory;
use plan::Prepared;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::{Duration, Instant},
};

use crate::{
    display::Bounds,
    display::FrameUpdate,
    game::{Game, WorldSession},
    settings::Language,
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
    selection: ritual::Selection,
    last_ritual: Option<Instant>,
    preview: Option<(Grid, BTreeMap<Grid, [Option<usize>; 2]>)>,
    picture: Option<Picture>,
    map_starts: (Option<WorldSession>, BTreeSet<Grid>),
    snapshots: snapshots::Snapshots,
}

#[derive(PartialEq)]
struct Picture {
    snapshot: Instant,

    bounds: Bounds,
    anchors: [Option<Rect>; 4],
    projection: Option<Projection>,
}

struct Cache {
    session: WorldSession,
    panel: Panel,
    snapshot: Snapshot,
    routes: Routes,
    content: Vec<Vec<Tag>>,
    changed_at: Instant,
    confirmed_at: Instant,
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
        cache.snapshot.links().len(),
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
        self.snapshots.finish();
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
            "edges": cache.snapshot.links().len(),
            "links_confirmed": cache.snapshot.edges.is_some(),
            "unread_nodes": cache.snapshot.unread_nodes,
            "age_ms":cache.confirmed_at.elapsed().as_millis(),

            "projected": self.picture.as_ref().map(|picture| picture.anchors.iter().flatten().count()),
            "ritual_paths": self.selection.planner.as_ref().map(|planner| planner.paths.len()),
            "sample": cache.snapshot.nodes.iter().filter(|node| !node.id.is_empty()).take(128).map(|node| json!({
                "grid": node.grid, "id": node.id, "name": node.name, "state": format!("{:?}", node.state),
                "badges": node.badges, "labels": node.content_labels,

            })).collect::<Vec<_>>(),
        }))
    }

    pub fn observe(&mut self, game: &Game, session: Option<WorldSession>, now: Instant) {
        if let Some(world) = session
            && self.history.owner.is_some_and(|owner| owner != world)
        {
            self.history = SearchHistory::default();
        }
        self.observe_world(now, session.is_some(), || game.world_unallocated());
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

        self.snapshots.invalidate();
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

    pub fn frame(
        &mut self,
        game: &Arc<Game>,
        session: WorldSession,
        bounds: Bounds,
        settings: &AtlasSettings,
        lang: Language,
        now: Instant,
    ) -> Option<FrameUpdate> {
        if !settings.enabled {
            self.clear();
            return None;
        }
        let panel = self.refresh_snapshot(game, session, now)?;
        let Some(cache) = self
            .cache
            .as_mut()
            .filter(|cache| cache.session == session && cache.panel.address == panel.address)
        else {
            return Some(FrameUpdate::Draw(Frame::default()));
        };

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
        self.history.paint_guide(
            &mut frame,
            &cache.prepared.as_ref().unwrap().remembered,
            &rects,
            bounds,
            lang,
        );
        self.picture = Some(picture);
        if ritual_active {
            let mut replan = self.selection.planner.is_none();
            if self
                .last_ritual
                .is_none_or(|last| now.duration_since(last) >= Duration::from_millis(150))
            {
                self.last_ritual = Some(now);
                let updated = Live::read(game, panel, &cache.snapshot.nodes);
                if updated != self.ritual {
                    self.ritual = updated;
                    self.preview = None;
                    replan = true;
                }
            }
            if settings.ritual_planner && replan {
                self.selection.replace(Some(Arc::new(
                    self.ritual
                        .as_ref()
                        .map_or_else(Planner::default, |live| live.plan(&cache.snapshot.nodes)),
                )));
            } else if !settings.ritual_planner {
                self.selection.replace(None);
            }

            if let Some(live) = &self.ritual {
                let hover = crate::platform::cursor(bounds)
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
                    self.selection.planner.as_deref(),
                    &self.selection.paths,
                    &mut frame.marks,
                );
            }
        } else {
            self.reset_ritual();
        }
        game.is_current(session).then_some(FrameUpdate::Draw(frame))
    }

    pub fn selection(&self) -> &ritual::Selection {
        &self.selection
    }

    pub fn toggle_path(&mut self, path: &[Grid]) {
        self.selection.toggle(path);
    }

    pub fn reset_ritual(&mut self) {
        self.ritual = None;
        self.selection.replace(None);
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
                old.confirmed_at = read_at;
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
            confirmed_at: read_at,
            snapshot,
            routes,
            content,
            states,

            prepared: None,
            geometry,
            geometry_bounds,
        }
    }
}
fn contains((p, size): Rect, [x, y]: Screen) -> bool {
    let [x, y] = [x as f32, y as f32];
    x >= p[0] && y >= p[1] && x <= p[0] + size[0] && y <= p[1] + size[1]
}
