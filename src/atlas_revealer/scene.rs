mod history;
mod paint;
mod plan;
mod projection;
#[cfg(feature = "diagnostics")]
pub(super) mod replay;
mod search;
mod snapshots;
#[cfg(test)]
mod tests;
use history::SearchHistory;
use plan::Prepared;
use projection::{Geometry, Picture};
use search::{MapContent, MapText};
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
    reader::{Grid, NodeGeometry, Panel, PanelState, Projection, Rect, Snapshot, State},
    ritual::{self, Live},
    routes::{Routes, group_targets, matches_group, normalize, path_color, query},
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
    visit: Option<snapshots::Visit>,
    cache: Option<Cache>,
    history: SearchHistory,
    ritual: ritual::Session,
    picture: Option<Picture>,
    map_starts: (Option<WorldSession>, BTreeSet<Grid>),
    snapshots: snapshots::Snapshots,
}

struct Cache {
    session: WorldSession,
    panel: Panel,
    snapshot: Snapshot,
    routes: Routes,
    content: Vec<MapContent>,
    changed_at: Instant,
    confirmed_at: Instant,
    prepared: Option<Prepared>,
    geometry: Geometry,

    states: BTreeMap<Grid, State>,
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
            "ritual_paths": self.ritual.selection.planner.as_ref().map(|planner| planner.paths.len()),
            "sample": cache.snapshot.nodes.iter().filter(|node| !node.id.is_empty()).take(128).map(|node| json!({
                "grid": node.grid, "id": node.id, "name": node.name, "state": format!("{:?}", node.state),
                "badges": node.badges, "labels": node.content_labels,

            })).collect::<Vec<_>>(),
        }))
    }

    fn observe_session(&mut self, session: WorldSession) {
        self.world = World::Present;
        if self.history.owner.is_some_and(|owner| owner != session) {
            self.history = SearchHistory::default();
        }
    }

    fn without_world(
        &mut self,
        now: Instant,
        unallocated: impl FnOnce() -> bool,
    ) -> Option<FrameUpdate> {
        if matches!(self.world, World::Unseen) {
            return None;
        }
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
        self.visit?;
        self.suspend_visit();
        Some(FrameUpdate::Waiting)
    }

    pub fn reset_world(&mut self) {
        self.world = World::Unseen;
        self.clear();
        self.history = SearchHistory::default();
        self.map_starts = Default::default();
    }
    pub fn clear(&mut self) {
        self.visit = None;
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
        session: Option<WorldSession>,
        bounds: Bounds,
        settings: &AtlasSettings,
        lang: Language,
        now: Instant,
    ) -> Option<FrameUpdate> {
        if !settings.enabled {
            self.clear();
            return None;
        }
        let Some(session) = session else {
            return self.without_world(now, || game.world_unallocated());
        };
        self.observe_session(session);
        let panel = match self.refresh_snapshot(game, session, now) {
            PanelState::Closed | PanelState::Unavailable => return None,
            PanelState::Loading => return Some(FrameUpdate::Waiting),
            PanelState::Ready(panel) => panel,
        };
        let Some(cache) = self
            .cache
            .as_mut()
            .filter(|cache| cache.session == session && cache.panel.address == panel.address)
        else {
            return Some(FrameUpdate::Waiting);
        };

        let ritual = if settings.predict_ritual || settings.ritual_planner {
            panel.ritual(game)
        } else {
            Some(false)
        };
        #[cfg(feature = "diagnostics")]
        let probe = super::perf::read_scope("camera_sample");
        let picture = Picture::sample(game, panel, bounds, &cache.snapshot, cache.changed_at);
        #[cfg(feature = "diagnostics")]
        drop(probe);
        if ritual == Some(false) && !self.ritual.active() && self.picture.as_ref() == Some(&picture)
        {
            return Some(FrameUpdate::Unchanged);
        }

        let rects = cache.geometry.project(game, &cache.snapshot, &picture);
        if cache.ensure_prepared(settings, lang) {
            let prepared = cache.prepared.as_ref().unwrap();
            if prepared.searching && !prepared.maps.iter().any(|item| item.search_match) {
                let missing = self.history.missing(cache, settings, lang);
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
        if ritual == Some(true) {
            let nodes = &cache.snapshot.nodes;
            self.ritual.update(
                now,
                nodes,
                settings.ritual_planner,
                || Live::read(game, panel, nodes),
                || {
                    settings
                        .predict_ritual
                        .then(|| crate::platform::cursor(bounds))
                        .flatten()
                        .and_then(|cursor| cache.snapshot.hovered_start(&rects, cursor))
                },
            );
            cache.paint_ritual(
                &rects,
                bounds,
                settings,
                self.ritual.preview(),
                &self.ritual.selection,
                &mut frame.marks,
            );
        } else if ritual.is_none() {
            self.ritual.suspend();
        } else {
            self.reset_ritual();
        }
        if !game.is_current(session) {
            self.suspend_visit();
            return Some(FrameUpdate::Waiting);
        }
        Some(FrameUpdate::Draw(frame))
    }

    pub fn selection(&self) -> &ritual::Selection {
        &self.ritual.selection
    }

    pub fn toggle_path(&mut self, path: &[Grid]) {
        self.ritual.selection.toggle(path);
    }

    pub fn reset_ritual(&mut self) {
        self.ritual.reset();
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

impl Snapshot {
    fn hovered_start(&self, rects: &BTreeMap<Grid, Rect>, cursor: Screen) -> Option<Grid> {
        self.nodes
            .iter()
            .filter(|node| node.state == State::Accessible)
            .find(|node| {
                rects
                    .get(&node.grid)
                    .is_some_and(|&rect| contains(rect, cursor))
            })
            .map(|node| node.grid)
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
        let (routes, geometry) = if let Some(mut old) = previous {
            let same_topology = Routes::same_topology(&old.snapshot, &snapshot);
            if same_topology && old.snapshot.nodes == snapshot.nodes {
                old.confirmed_at = read_at;
                old.panel = panel;
                old.snapshot = snapshot;
                return old;
            }
            let geometry = old.geometry.remap(&old.snapshot, &snapshot);
            let routes = if same_topology {
                old.routes
            } else {
                Routes::build(&snapshot)
            };
            (routes, geometry)
        } else {
            (Routes::build(&snapshot), Geometry::default())
        };
        #[cfg(feature = "diagnostics")]
        let _perf = crate::atlas_revealer::perf::scope("index_maps");
        let content = snapshot.nodes.iter().map(MapContent::new).collect();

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
        }
    }
}
fn contains((p, size): Rect, [x, y]: Screen) -> bool {
    let [x, y] = [x as f32, y as f32];
    x >= p[0] && y >= p[1] && x <= p[0] + size[0] && y <= p[1] + size[1]
}
