#[cfg(feature = "diagnostics")]
use crate::{
    game::{Game, Session},
    overlay::Bounds,
};

mod content;
pub(crate) mod journal;
mod metadata;
#[cfg(feature = "diagnostics")]
pub(crate) mod perf;
mod reader;
pub(crate) mod rewards;
#[cfg(test)]
pub(crate) use reader::Panel;
pub mod ritual;
mod routes;
mod scene;
pub mod settings;

pub use scene::FrameUpdate;
pub use scene::Scene;
use settings::Rgba;

pub type Screen = [i32; 2];

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Glyph {
    Boss,
    Breach,
    Expedition,
    Mirror,
    Ritual,
    Irradiated,
    Abyss,
    Vaal,
    Essence,
    Chest,
    Spirit,
    Shrine,
    Hazard,
    Route,
    Biome,
    Forest,
    Corruption,
    Ship,
}

#[derive(Debug, PartialEq)]
pub enum Mark {
    Line {
        from: Screen,
        to: Screen,
        color: Rgba,
        width: i32,
    },
    Dot {
        at: Screen,
        color: Rgba,
        radius: i32,
        outline: Option<Rgba>,
    },
    Waypoint {
        at: Screen,
        radius: i32,
        color: Rgba,
    },
    Icon {
        at: Screen,
        radius: i32,
        glyph: Glyph,
    },
    Label {
        at: Screen,
        text: String,
        font: i32,
        foreground: Rgba,
        background: Option<Rgba>,
        border: Option<(Rgba, i32)>,
    },
}

#[derive(Debug, Default, PartialEq)]
pub struct Frame {
    pub marks: Vec<Mark>,
}

#[cfg(feature = "diagnostics")]
pub fn probe(
    game: &Game,
    session: Session,
    bounds: Bounds,
    settings: &crate::settings::Settings,
) -> Result<(), Box<dyn std::error::Error>> {
    let panel = reader::Panel::find(game, session).ok_or("Atlas panel is not visible")?;
    let snapshot = reader::Snapshot::read(game, panel).ok_or("Atlas snapshot is unavailable")?;
    let node_positions: std::collections::BTreeSet<_> =
        snapshot.nodes.iter().map(|node| node.grid).collect();
    let connected = snapshot
        .edges
        .iter()
        .filter(|edge| edge.iter().all(|grid| node_positions.contains(grid)))
        .count();
    println!("Atlas edges with both endpoints loaded: {connected}");
    let players = snapshot
        .nodes
        .iter()
        .filter(|n| n.id == rewards::PLAYER_HIDEOUT)
        .count();
    let rewards = snapshot.nodes.iter().filter(|n| n.reward.is_some()).count();
    let stats = ritual::atlas_stats(game, panel);
    println!(
        "Player hideouts: {players}, rewards: {rewards}, Atlas stats: {:?}",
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
    println!(
        "Atlas at {:#x}: {} children, {} nodes ({accessible} accessible, {completed} completed), {} edges, {} ships ({} visible), ritual={}",
        panel.address,
        panel.count,
        snapshot.nodes.len(),
        snapshot.edges.len(),
        snapshot.ships.len(),
        snapshot.ships.iter().filter(|ship| ship.visible).count(),
        panel.ritual(game),
    );
    if panel.ritual(game) {
        if let Some(live) = ritual::Live::read(game, panel, &snapshot.nodes) {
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
    for node in snapshot
        .nodes
        .iter()
        .filter(|node| metadata::is_hideout(&node.id) || metadata::is_hideout(&node.name))
    {
        println!(
            "Hideout {:?} {:?} {} ({}) reward={:?}",
            node.grid, node.state, node.name, node.id, node.reward
        );
    }
    let reward_labels: std::collections::BTreeSet<_> = snapshot
        .nodes
        .iter()
        .filter_map(|node| node.reward.as_ref().map(|reward| reward.label()))
        .collect();
    let frame = scene::probe_frame(
        game,
        session,
        panel,
        bounds,
        snapshot,
        &settings.atlas_revealer,
        settings.language,
    );
    let mut routes = 0;
    for mark in frame.marks {
        match mark {
            Mark::Label { at, text, .. } if reward_labels.contains(&text) => {
                println!("Atlas reward label {at:?}: {text}");
            }
            Mark::Line { .. } => routes += 1,
            _ => {}
        }
    }
    println!("Atlas frame line marks: {routes}");
    perf::flush();
    Ok(())
}
