//! Shared screen-space shapes. Radar keeps its borrowed, terrain-specific frame.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

pub type Rgba = [u8; 4];
pub type Screen = [i32; 2];

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "diagnostics", derive(serde::Serialize))]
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
}

#[derive(Debug, PartialEq)]
#[cfg_attr(feature = "diagnostics", derive(serde::Serialize))]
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

pub enum FrameUpdate {
    Waiting,
    Draw(Frame),
    Unchanged,
}
