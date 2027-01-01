use super::*;
use crate::bug_reports;
use crate::navigation::RouteSearch;
use serde_json::json;

impl World {
    pub(super) fn log_area(&self, game: &Game, settings: &Settings) {
        bug_reports::event(
            "area",
            json!(self.area.as_ref().map(|area| json!({
                "code": area.code, "name": area.name, "hub": area.hub,
                "instance": self.session.map(|session| session.world.hash),
                "client": game.diagnostic_client(),
            }))),
        );
        if let Some(area) = &self.area
            && area.hub
            && settings.hide_hubs
        {
            println!("Radar hidden in {} ({})", area.name, area.code);
        }
    }
}

impl Scene {
    pub(super) fn log_ready(&self, area: &Area) {
        println!(
            "{} ({}): {} x {} grid, {} POIs, cell elevations={}",
            area.name,
            area.code,
            self.grid.width,
            self.grid.height,
            self.points.len(),
            !self.grid.sub_heights.is_empty()
        );
    }
}

impl Radar {
    pub fn diagnostics(&self, session: Session) -> Option<serde_json::Value> {
        let scene = self
            .world
            .scene
            .as_ref()
            .filter(|scene| session == scene.session)?;
        Some(json!({
            "terrain": [scene.grid.width, scene.grid.height], "tiles_ready": scene.tiles_ready,
            "points": bug_reports::points(&scene.points), "selected": scene.routes.selected,
            "routes": scene.routes.visible.iter().take(12).map(|route| route.path.len()).collect::<Vec<_>>(),
        }))
    }

    pub fn log_frame(&self, view: Option<View>) {
        let world = &self.world;
        let scene = world.scene.as_ref();
        bug_reports::event(
            "radar",
            json!({
                "area": world.area.as_ref().map(|area| &area.code),
                "instance": world.session.map(|session| session.world.hash),
                "visible": view.is_some(),
                "view": view.map(View::diagnostic),
                "building": world.building.is_some(),
                "tiles_ready": scene.is_some_and(|scene| scene.tiles_ready),
                "terrain": scene.map(|scene| [scene.grid.width, scene.grid.height]),
                "targets": scene.map(|scene| scene.points.iter()
                    .filter(|point| matches!(point.kind, Kind::Exit | Kind::Quest | Kind::Boss | Kind::Landmark))
                    .map(|point| (point.kind.style(), point.name.as_str()))
                    .collect::<std::collections::BTreeSet<_>>()),
                "counts": scene.map(|scene| bug_reports::point_counts(&scene.points)),
            }),
        );
    }
}

pub fn probe(
    game: &Game,
    session: Session,
    bounds: Bounds,
    settings: &Settings,
    dump_tiles: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let area = game.area(session.world).ok_or("World area unavailable")?;
    println!(
        "Area {} ({}) hub={}, radar_hidden={}",
        area.name,
        area.code,
        area.hub,
        area.hub && settings.hide_hubs
    );
    if let Some(resources) = game.resources(session.world) {
        println!(
            "Resources: Hiveblood {:?}, Gold {:?}",
            resources.hiveblood, resources.gold
        );
    }
    if area.hub && settings.hide_hubs && !dump_tiles {
        return Ok(());
    }
    let tiles = game.tile_data(session).unwrap_or_default();
    let scene = InitialScan::read(game, session, &area, scan_options(settings), &tiles)
        .ok_or("Terrain unavailable")?
        .into_scene(&mut Remembered::default(), None);
    scene.log_ready(&area);
    let player = game
        .position(session.render)
        .ok_or("Player position unavailable")?;
    println!(
        "Player {player:?}; map {:?}",
        game.map_view(session, bounds.width, bounds.height, settings, None)
    );
    let slopes = scene.contour.iter().filter(|[a, b]| a.z != b.z).count();
    println!(
        "Terrain outline: {} segments, {slopes} elevation transitions",
        scene.contour.len()
    );
    let mut search = RouteSearch::default();
    let reached = HashSet::new();
    for point in &scene.points {
        let route = if routes::route_candidate(point, settings, &reached) {
            let cells = scene.grid.route(
                player,
                point.position,
                &scene.doors,
                settings.routes.smooth,
                &mut search,
                || false,
            );
            scene.grid.route_positions(&cells).len()
        } else {
            0
        };
        println!(
            "{:?}/{} {:?} {} ({} route vertices)",
            point.kind, point.style, point.position, point.name, route
        );
    }
    if dump_tiles {
        for path in game.tile_paths(session).unwrap_or_default() {
            println!("{path}");
        }
    }
    Ok(())
}
