#[cfg(feature = "diagnostics")]
use crate::{
    game::{Game, Session},
    overlay::Bounds,
};

mod content;
mod metadata;
mod reader;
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
) -> Result<(), Box<dyn std::error::Error>> {
    let panel = reader::Panel::find(game, session).ok_or("Atlas panel is not visible")?;
    let snapshot = reader::Snapshot::read(game, panel).ok_or("Atlas snapshot is unavailable")?;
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
    Ok(())
}
