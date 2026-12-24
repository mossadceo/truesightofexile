#[cfg(feature = "diagnostics")]
use crate::{
    display::Bounds,
    game::{Game, WorldSession},
};

mod content;

mod metadata;
#[cfg(feature = "diagnostics")]
pub(crate) mod perf;
mod reader;
pub mod recruits;

#[cfg(test)]
pub(crate) use reader::{Panel, PanelState};
pub mod ritual;
mod routes;
mod scene;
pub mod settings;

use crate::display::{Frame, Glyph, Mark, Screen};
pub use scene::Scene;

#[cfg(feature = "diagnostics")]
impl reader::Snapshot {
    fn edge_count_label(&self) -> String {
        self.edges
            .as_ref()
            .map_or_else(|| "?".into(), |edges| edges.len().to_string())
    }
}

#[cfg(feature = "diagnostics")]
pub fn replay(
    path: &std::path::Path,
    settings: &crate::settings::Settings,
) -> Result<(), Box<dyn std::error::Error>> {
    scene::replay::run(path, &settings.atlas_revealer, settings.language)
}

#[cfg(feature = "diagnostics")]
pub fn probe(
    game: &Game,
    session: WorldSession,
    bounds: Bounds,
    settings: &crate::settings::Settings,
    capture: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let panel = reader::Panel::find(game, session).ok_or("Atlas panel is not visible")?;
    let snapshot = reader::Snapshot::read(game, panel).ok_or("Atlas snapshot is unavailable")?;
    let node_positions: std::collections::BTreeSet<_> =
        snapshot.nodes.iter().map(|node| node.grid).collect();
    if let Some(edges) = &snapshot.edges {
        let connected = edges
            .iter()
            .filter(|edge| edge.iter().all(|grid| node_positions.contains(grid)))
            .count();
        println!("Atlas edges with both endpoints loaded: {connected}");
    }

    let stats = ritual::atlas_stats(game, panel);
    println!(
        "Atlas stats: {:?}",
        stats.as_ref().map(|values| values.len())
    );
    for axis in 0..2 {
        let positions = node_positions.iter().map(|grid| grid[axis]);
        if let Some(min) = positions.clone().min()
            && let Some(max) = positions.max()
        {
            println!("Loaded {} range: {min}..={max}", ["X", "Y"][axis]);
        }
    }
    let accessible = snapshot
        .nodes
        .iter()
        .filter(|node| node.state == reader::State::Accessible)
        .count();
    let completed = snapshot
        .nodes
        .iter()
        .filter(|node| node.state == reader::State::Completed)
        .count();
    let ritual = panel.ritual(game).unwrap_or_default();
    println!(
        "Atlas at {:#x}: {} children, {} nodes ({accessible} accessible, {completed} completed), {} edges, ritual={}",
        panel.address,
        panel.count,
        snapshot.nodes.len(),
        snapshot.edge_count_label(),
        ritual,
    );
    let live = ritual
        .then(|| ritual::Live::read(game, panel, &snapshot.nodes))
        .flatten();
    if ritual {
        if let Some(live) = &live {
            let plan = live.plan(&snapshot.nodes);
            println!(
                "Ritual: {} starts, {} chains, capped={}",
                plan.starts,
                plan.paths.len(),
                plan.capped
            );
            live.probe_outcomes(game, &snapshot.nodes);
        } else {
            println!("Ritual line data is unavailable");
        }
    }
    for node in snapshot
        .nodes
        .iter()
        .filter(|node| !node.id.is_empty())
        .take(20)
    {
        println!(
            "{} {:?} {:?} biome={} {:?} {:?} badges={:?} tokens={:?}",
            node.widget.index,
            node.grid,
            node.state,
            node.biome,
            node.id,
            node.name,
            node.badges,
            node.tokens
        );
        if let Some(rect) = node.widget.rect(game, bounds) {
            println!("  rectangle {rect:?}");
        }
    }

    let recording =
        scene::replay::Capture::record(game, session, panel, bounds, snapshot, live.as_ref())?;
    if capture {
        recording.save()?;
    }
    recording.inspect(&settings.atlas_revealer, settings.language)?;
    perf::flush();
    Ok(())
}
