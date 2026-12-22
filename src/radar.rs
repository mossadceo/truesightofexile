//! Owns the terrain scene, per-area memory, point scans and route jobs.
//! The application only decides when Radar may run and where to display the frame.
use crate::{
    atlas::{self, Atlas},
    display::Bounds,
    game::{self, Area, Game, Grid, Kind, Point, Position, ScanOptions, Session, WorldSession},
    map_ui::View,
    navigation::{self, RouteSearch},
    offsets,
    settings::Settings,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::Path,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

#[cfg(feature = "diagnostics")]
mod diagnostics;
#[cfg(feature = "diagnostics")]
pub use diagnostics::probe;
mod points;
mod routes;
#[cfg(test)]
mod tests;

use routes::RouteBatch;

const REFRESH: Duration = Duration::from_millis(350);
pub type Contour = Arc<[[Position; 2]]>;

pub struct Update<'a> {
    pub frame: Frame<'a>,
    pub contour: &'a Contour,
    pub changed: bool,
}

pub struct Radar {
    icons: Option<Atlas>,
    world: World,
    dirty: bool,
}

#[derive(Default)]
struct World {
    session: Option<Session>,
    area: Option<Area>,
    remembered: VecDeque<(u32, Remembered)>,
    scene: Option<Scene>,
    building: Option<mpsc::Receiver<Option<Scene>>>,
    next_refresh: Option<Instant>,
    scan_due: bool,
    last_view: Option<(i32, i32, View)>,
}

fn scan_options(settings: &Settings) -> ScanOptions {
    ScanOptions {
        hide_sleeping: settings.hide_sleeping,
        auto_coop: settings.auto_coop,
        supplies_chest: settings.style("supplies_chest").show,
    }
}

fn routes_changed(old: &Settings, next: &Settings) -> bool {
    old.show_routes != next.show_routes
        || old.routes != next.routes
        || old.styles.len() != next.styles.len()
        || next.styles.iter().any(|(key, style)| {
            let Some(previous) = old.styles.get(key) else {
                return true;
            };
            (
                previous.path,
                previous.show,
                previous.size == 0,
                previous.color,
            ) != (style.path, style.show, style.size == 0, style.color)
        })
}

impl Radar {
    pub fn new(settings: &Settings, config: &Path) -> Self {
        Self {
            icons: load_atlas(settings, config),
            world: World::default(),
            dirty: true,
        }
    }

    pub fn disconnect(&mut self) {
        self.world = World::default();
        self.dirty = true;
    }

    pub fn configure(&mut self, old: &Settings, next: &Settings, config: &Path, reload: bool) {
        if reload || old.atlas != next.atlas {
            self.icons = load_atlas(next, config);
            self.dirty = true;
        }
        let world = &mut self.world;
        if routes_changed(old, next) {
            if let Some(scene) = &mut world.scene {
                scene.invalidate_routes();
            }
            self.dirty = true;
        }
        if old.hide_hubs != next.hide_hubs || scan_options(old) != scan_options(next) {
            world.next_refresh = None;
            self.dirty = true;
        }
        if old.large != next.large || old.mini != next.mini || old.large_clip != next.large_clip {
            world.last_view = None;
            self.dirty = true;
        }
        self.dirty |= old.contour != next.contour
            || old.contour_in_clip != next.contour_in_clip
            || old.poi_in_clip != next.poi_in_clip
            || old.styles != next.styles
            || old.uniform_icons != next.uniform_icons
            || old.uniform_icon_size != next.uniform_icon_size;
    }

    pub fn world_session(&self) -> Option<WorldSession> {
        self.world.session.map(|s| s.world)
    }

    pub fn in_hub(&self) -> bool {
        self.world.area.as_ref().is_some_and(|area| area.hub)
    }

    /// Keep hub detection alive when only Radar is paused.
    pub fn prepare(&mut self, game: &Arc<Game>, settings: &Settings, now: Instant) {
        let world = &mut self.world;
        let refresh = world.next_refresh.is_none_or(|due| now >= due);
        if refresh {
            world.next_refresh = Some(now + REFRESH);
            world.observe_area(game, settings);
            world.scan_due = true;
        }
        let (Some(session), Some(area)) = (world.session, world.area.as_ref()) else {
            return;
        };
        if area.hub && settings.hide_hubs {
            world.scene = None;
            world.building = None;
            return;
        }

        // Retain a usable partial scene while waiting for complete tile data.
        let mut retry = false;
        if let Some(job) = &world.building {
            match job.try_recv() {
                Ok(Some(scene)) => {
                    world.building = None;
                    if scene.session == session
                        && scene.scan_options == scan_options(settings)
                        && game.is_current(session.world)
                    {
                        world.scene = Some(scene);
                        world.scan_due = false;
                        self.dirty = true;
                    } else {
                        retry = true;
                    }
                }
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => world.building = None,
                Err(mpsc::TryRecvError::Empty) => (),
            }
        }
        if (refresh || retry)
            && world.building.is_none()
            && world.scene.as_ref().is_none_or(|scene| !scene.tiles_ready)
        {
            let expected = world
                .scene
                .as_ref()
                .map(|s| s.grid.tile_count() * offsets::TILE_STRIDE);
            world.building = Some(Scene::build(
                Arc::clone(game),
                session,
                area.clone(),
                scan_options(settings),
                expected,
            ));
        }
    }

    pub fn frame<'a>(
        &'a mut self,
        game: &Arc<Game>,
        settings: &'a Settings,
        bounds: Bounds,
        checked: Option<WorldSession>,
        now: Instant,
    ) -> Option<Update<'a>> {
        let world = &mut self.world;
        let scene = world.scene.as_mut()?;
        if !game.is_current(scene.session.world)
            || (checked != Some(scene.session.world)
                && game.passive_tree_visible(scene.session.world))
        {
            return None;
        }
        let memory = area_memory(&mut world.remembered, scene.session.world.hash);
        self.dirty |= scene.poll_points(
            game,
            scan_options(settings),
            memory,
            std::mem::take(&mut world.scan_due),
        );
        let player = game.position(scene.session.render)?;
        if !scene.grid.contains(player) {
            return None;
        }
        let previous = world
            .last_view
            .filter(|&(w, h, _)| (w, h) == (bounds.width, bounds.height))
            .map(|(_, _, view)| view);
        let view = game.map_view(
            scene.session,
            bounds.width,
            bounds.height,
            settings,
            previous,
        )?;
        world.last_view = Some((bounds.width, bounds.height, view));
        self.dirty |= scene.update_routes(player, memory, settings, now);
        // Keep the second read. Path preparation may be slower than player movement.
        let player = game.position(scene.session.render)?;
        if !scene.grid.contains(player) {
            return None;
        }
        Some(Update {
            frame: Frame {
                player: radar_center(player, scene.coop.as_ref(), settings.auto_coop),
                view,
                contour: &scene.contour,
                points: &scene.points,
                routes: if settings.show_routes {
                    &scene.routes
                } else {
                    &[]
                },
                selected: scene.selected,
                atlas: self.icons.as_ref(),
                settings,
                reached_sockets: &memory.runestones,
                reached: &memory.reached,
            },
            changed: std::mem::take(&mut self.dirty),
            contour: &scene.contour,
        })
    }
}

impl World {
    fn observe_area(&mut self, game: &Game, _settings: &Settings) {
        let session = game.session();
        if self.session == session && self.area.is_some() {
            return;
        }
        if self.session != session {
            self.last_view = None;
            self.scene = None;
            self.building = None;
        }
        self.session = session;
        self.area = session.and_then(|s| game.area(s.world));
        #[cfg(feature = "diagnostics")]
        self.log_area(game, _settings);
    }
}

impl Scene {
    fn build(
        game: Arc<Game>,
        session: Session,
        area: Area,
        options: ScanOptions,
        expected: Option<usize>,
    ) -> mpsc::Receiver<Option<Scene>> {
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
}
#[derive(Clone, Copy)]
pub struct Frame<'a> {
    pub player: Position,
    pub view: View,
    pub contour: &'a [[Position; 2]],
    pub points: &'a [Point],
    pub routes: &'a [Route],
    pub selected: Option<usize>,
    pub atlas: Option<&'a Atlas>,
    pub settings: &'a Settings,
    pub reached_sockets: &'a std::collections::HashSet<usize>,
    pub reached: &'a std::collections::HashSet<usize>,
}

#[derive(Clone, PartialEq)]
pub struct Route {
    pub id: usize,
    pub path: Vec<Position>,
    pub color: [u8; 3],
}

fn radar_center(player: Position, companion: Option<&Point>, enabled: bool) -> Position {
    let Some(other) = companion.filter(|_| enabled) else {
        return player;
    };
    Position {
        x: (player.x + other.position.x) / 2.0,
        y: (player.y + other.position.y) / 2.0,
        z: (player.z + other.position.z) / 2.0,
    }
}

fn load_atlas(settings: &Settings, config: &std::path::Path) -> Option<atlas::Atlas> {
    match settings.load_atlas(config) {
        Ok(atlas) => atlas,
        Err(_error) => {
            #[cfg(feature = "diagnostics")]
            eprintln!(
                "Icon atlas {}: {_error}. Using map markers.",
                settings.atlas_path(config).display()
            );
            None
        }
    }
}

struct Scene {
    session: Session,
    grid: Arc<Grid>,
    tiles_ready: bool,
    contour: Arc<[[Position; 2]]>,
    landmarks: Vec<Point>,
    points: Vec<Point>,
    doors: HashSet<[usize; 2]>,
    routes: Vec<Route>,
    selected: Option<usize>,
    coop: Option<Point>,
    point_scan: Option<mpsc::Receiver<Vec<Point>>>,
    scan_options: ScanOptions,
    motion_cursor: usize,
    job: Option<mpsc::Receiver<RouteBatch>>,
    search: RouteSearch,
    last_job: Option<Instant>,
    last_full: Option<Instant>,
    cached: HashMap<usize, (Position, Vec<[usize; 2]>)>,
}

#[derive(Default)]
struct Remembered {
    reached: HashSet<usize>,
    runestones: HashSet<usize>,
    static_points: HashMap<usize, Point>,
}

fn area_memory(areas: &mut VecDeque<(u32, Remembered)>, hash: u32) -> &mut Remembered {
    const RECENT_AREAS: usize = 16;
    if areas.front().is_none_or(|(current, _)| *current != hash) {
        let memory = areas
            .iter()
            .position(|(key, _)| *key == hash)
            .and_then(|index| areas.remove(index))
            .map(|(_, memory)| memory)
            .unwrap_or_default();
        areas.push_front((hash, memory));
        areas.truncate(RECENT_AREAS);
    }
    &mut areas.front_mut().unwrap().1
}

impl Scene {
    fn read(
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
        let mut scene = Self {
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
            scan_options: options,
            motion_cursor: 0,
            job: None,
            search: RouteSearch::default(),
            last_job: None,
            last_full: None,
            cached: HashMap::new(),
        };
        scene.set_points(
            game.points(session, &scene.grid, options),
            options,
            &mut Remembered::default(),
        );
        if !game.is_current(session.world) {
            return None;
        }
        #[cfg(feature = "diagnostics")]
        println!(
            "{} ({code}): {} x {} grid, {} POIs, cell elevations={}",
            area.name,
            scene.grid.width,
            scene.grid.height,
            scene.points.len(),
            !scene.grid.sub_heights.is_empty()
        );
        Some(scene)
    }
}
fn distance(a: Position, b: Position) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}
