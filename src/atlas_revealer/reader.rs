use super::rewards::{PLAYER_HIDEOUT, Reward};
use crate::{
    game::{Game, Session, float},
    memory::{dword, word},
    offsets::{
        IN_GAME_CONTROLLER_UI, UI_CHILDREN, UI_FLAGS, UI_MODIFIER, UI_MULTIPLIER, UI_PARENT,
        UI_POSITION, UI_SCALE_INDEX, UI_SIZE,
    },
    overlay::Bounds,
};

pub type Grid = [i32; 2];
pub type Rect = ([f32; 2], [f32; 2]);

const DESKTOP_WORLD_PATHS: &[&[usize]] = &[&[21]];
const STEAM_DESKTOP_WORLD_PATHS: &[&[usize]] = &[&[23], &[22]];
const CONTROLLER_WORLD_PATH: &[usize] = &[17, 2, 3, 0];
const CONTROLLER_ALTERNATE_WORLD_PATH: &[usize] = &[16, 2, 3, 0];
const PANEL_EDGES: usize = 0x590;
const PANEL_LINE_MODE: usize = 0x61f;
const NODE_MAP_DATA: usize = 0x2f0;
const NODE_WORLD_AREA: usize = 0x300;
const NODE_BIOME: usize = 0x32e;
const NODE_STATUS: usize = 0x32f;
const NODE_GRID: usize = 0x320;
const NODE_MODS: usize = 0x360;
const NODE_BADGES: usize = 0x378;
const SHIP_ROW: usize = 0x308;
const SHIP_GRID: usize = 0x318;
const SHIP_KIND: usize = 0x320;
const VISIBLE: u32 = 0x800;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Panel {
    pub address: usize,
    pub world_ui: usize,
    children: usize,
    pub count: usize,
}

impl Panel {
    #[cfg(test)]
    pub(super) fn fixture() -> Self {
        Self {
            address: 1,
            world_ui: 2,
            children: 3,
            count: 4,
        }
    }

    pub fn find(game: &Game, session: Session) -> Option<Self> {
        let desktop = game.desktop_ui_offset();
        let desktop_paths = if game.uses_steam_1_0_layout() {
            STEAM_DESKTOP_WORLD_PATHS
        } else {
            DESKTOP_WORLD_PATHS
        };
        for (offset, world_path) in desktop_paths.iter().map(|&path| (desktop, path)).chain([
            (IN_GAME_CONTROLLER_UI, CONTROLLER_WORLD_PATH),
            (IN_GAME_CONTROLLER_UI, CONTROLLER_ALTERNATE_WORLD_PATH),
        ]) {
            let Some(root) = game.mem.pointer(session.state + offset) else {
                continue;
            };
            let Some(world_ui) = world_path
                .iter()
                .try_fold(root, |element, &index| game.child(element, index))
            else {
                continue;
            };
            let address = game.child(world_ui, 0).and_then(|map| game.child(map, 6));
            let Some(address) = address.filter(|&panel| game.ui_visibility(panel) == Some(true))
            else {
                continue;
            };
            let Some((children, count)) = game.mem.vector(address + UI_CHILDREN, 8, 10_000) else {
                continue;
            };
            if count > 0
                && (!game.uses_steam_1_0_layout()
                    || game
                        .mem
                        .vector(address + panel_data_offset(game, PANEL_EDGES), 20, 40_000)
                        .is_some())
            {
                return Some(Self {
                    address,
                    world_ui,
                    children,
                    count,
                });
            }
        }
        None
    }

    pub fn ritual(self, game: &Game) -> bool {
        game.mem
            .array::<1>(self.address + panel_data_offset(game, PANEL_LINE_MODE))
            .is_some_and(|[mode]| mode != 0)
    }
}

pub(super) fn panel_data_offset(game: &Game, offset: usize) -> usize {
    offset
        + if game.uses_steam_1_0_layout() {
            0x58
        } else {
            0
        }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Widget {
    pub address: usize,
    pub index: usize,
}

impl Widget {
    pub fn rect(self, game: &Game, bounds: Bounds) -> Option<Rect> {
        game.ui_rect(
            self.address,
            bounds.width as f32 / 2560.0,
            bounds.height as f32 / 1600.0,
        )
    }
}

#[derive(PartialEq)]
pub struct Projection {
    panel: Panel,
    bounds: Bounds,
    base: [f32; 2],
    shift: [f32; 2],
    scale: [f32; 2],
}

#[derive(Clone, Copy)]
pub(super) struct NodeGeometry {
    offset: [f32; 2],
    size: [f32; 2],
    follows_shift: bool,
}

impl Projection {
    pub fn new(game: &Game, panel: Panel, bounds: Bounds) -> Option<Self> {
        let scale = [bounds.width as f32 / 2560.0, bounds.height as f32 / 1600.0];
        let (base, _) = game.ui_rect(panel.address, scale[0], scale[1])?;
        let data = game.mem.array::<{ UI_SIZE + 8 }>(panel.address)?;
        let factors = ui_scale(&data, scale);
        let shift =
            std::array::from_fn(|axis| float(&data, UI_MODIFIER + axis * 4) * factors[axis]);
        Some(Self {
            panel,
            bounds,
            base,
            shift,
            scale,
        })
    }

    pub fn rect(&self, game: &Game, widget: Widget) -> Option<Rect> {
        self.geometry(game, widget)
            .map(|geometry| self.project(geometry))
            .or_else(|| widget.rect(game, self.bounds))
    }

    pub(super) fn geometry(&self, game: &Game, widget: Widget) -> Option<NodeGeometry> {
        let data = game.mem.array::<{ UI_SIZE + 8 }>(widget.address)?;
        if word(&data, 8) != widget.address || word(&data, UI_PARENT) != self.panel.address {
            return None;
        }
        let factors = ui_scale(&data, self.scale);
        let offset =
            std::array::from_fn(|axis| float(&data, UI_POSITION + axis * 4) * factors[axis]);
        let size = std::array::from_fn(|axis| float(&data, UI_SIZE + axis * 4) * factors[axis]);
        offset
            .into_iter()
            .chain(size)
            .all(f32::is_finite)
            .then_some(NodeGeometry {
                offset,
                size,
                follows_shift: dword(&data, UI_FLAGS) & 0x400 != 0,
            })
    }

    pub(super) fn camera_origin(&self) -> [f64; 2] {
        std::array::from_fn(|axis| f64::from(self.base[axis] + self.shift[axis]))
    }

    pub(super) fn project(&self, geometry: NodeGeometry) -> Rect {
        let position = std::array::from_fn(|axis| {
            self.base[axis]
                + geometry.offset[axis]
                + if geometry.follows_shift {
                    self.shift[axis]
                } else {
                    0.0
                }
        });
        (position, geometry.size)
    }
}

fn ui_scale(data: &[u8], [sx, sy]: [f32; 2]) -> [f32; 2] {
    let local = float(data, UI_MULTIPLIER);
    match data[UI_SCALE_INDEX] {
        1 => [sx * local; 2],
        2 => [sy * local; 2],
        3 => [sx * local, sy * local],
        _ => [local; 2],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Locked,
    Accessible,
    InProgress,
    Completed,
}

impl From<u8> for State {
    fn from(flags: u8) -> Self {
        if flags & 2 != 0 {
            Self::Completed
        } else if flags & 1 != 0 {
            Self::Accessible
        } else {
            Self::Locked
        }
    }
}

#[derive(Eq, PartialEq)]
pub struct Node {
    pub widget: Widget,
    pub grid: Grid,
    pub id: String,
    pub name: String,
    pub biome: u8,
    pub state: State,
    pub badges: Vec<u8>,
    pub badge_widgets: Vec<u32>,
    pub content_labels: Vec<String>,
    pub tokens: Vec<[u32; 2]>,
    pub reward: Option<Reward>,
}

#[derive(Eq, PartialEq)]
pub struct Ship {
    pub widget: Widget,
    pub grid: Grid,
    pub visible: bool,
}

pub struct Snapshot {
    pub nodes: Vec<Node>,
    pub edges: Vec<[Grid; 2]>,
    pub ships: Vec<Ship>,
}

impl Snapshot {
    pub fn read(game: &Game, panel: Panel) -> Option<Self> {
        #[cfg(feature = "diagnostics")]
        let _perf = super::perf::read_scope("snapshot");
        let mut snapshot = Self {
            nodes: Vec::new(),
            edges: Vec::new(),
            ships: Vec::new(),
        };
        let mut addresses = vec![0; panel.count * 8];
        if !game.mem.read(panel.children, &mut addresses) {
            return None;
        }
        for index in 0..panel.count {
            let address = word(&addresses, index * 8);
            if !crate::memory::pointer(address) {
                continue;
            }
            let widget = Widget { address, index };
            let Some(header) = game.mem.array::<{ UI_FLAGS + 4 }>(address) else {
                continue;
            };
            if word(&header, 8) != address {
                continue;
            }
            let flags = dword(&header, UI_FLAGS);
            if matches!(flags & !VISIBLE, 0x5426f3 | 0x4426f3) {
                if let Some(node) = read_node(game, widget) {
                    snapshot.nodes.push(node);
                }
            } else if game.mem.u32(address + SHIP_KIND) == Some(2)
                && game.mem.pointer(address + SHIP_ROW).is_some()
                && let Some(position) = game.mem.array::<8>(address + SHIP_GRID)
            {
                snapshot.ships.push(Ship {
                    widget,
                    grid: grid(&position, 0),
                    visible: flags & VISIBLE != 0,
                });
            }
        }
        if snapshot.nodes.is_empty() {
            return None;
        }
        if let Some((start, count)) = game.mem.vector(
            panel.address + panel_data_offset(game, PANEL_EDGES),
            20,
            40_000,
        ) {
            let mut edges = vec![0; count * 20];
            if game.mem.read(start, &mut edges) {
                for edge in edges.chunks_exact(20) {
                    let from = grid(edge, 4);
                    let to = grid(edge, 12);
                    if to != [0, 0] && from != to {
                        snapshot.edges.push([from.min(to), from.max(to)]);
                    }
                }
                snapshot.edges.sort_unstable();
                snapshot.edges.dedup();
            }
        }
        Some(snapshot)
    }
}

fn read_node(game: &Game, widget: Widget) -> Option<Node> {
    let address = widget.address;
    let node_shift = if game.uses_steam_1_0_layout() {
        0x28
    } else {
        0
    };
    let data = game
        .mem
        .array::<{ NODE_BADGES + 16 - NODE_MAP_DATA }>(address + NODE_MAP_DATA + node_shift)?;
    let at = |offset| offset - NODE_MAP_DATA;
    let row = if game.uses_steam_1_0_layout() {
        Some(word(&data, at(NODE_MAP_DATA + 8)))
    } else {
        game.mem.pointer(word(&data, at(NODE_MAP_DATA)))
    };
    let id = row
        .and_then(|row| game.mem.pointer(row))
        .and_then(|text| game.mem.utf16(text, 128))
        .unwrap_or_default();
    let name_row = if game.uses_steam_1_0_layout() {
        row.unwrap_or_default()
    } else {
        word(&data, at(NODE_WORLD_AREA))
    };
    let name = name_row
        .checked_add(8)
        .and_then(|row| game.mem.pointer(row))
        .and_then(|text| game.mem.utf16(text, 128))
        .filter(|name| !name.is_empty() && !name.chars().any(char::is_control))
        .unwrap_or_else(|| id.clone());
    let begin = word(&data, at(NODE_BADGES));
    let end = word(&data, at(NODE_BADGES) + 8);
    let mut badges = Vec::new();
    if let Some(len @ 1..=64) = end.checked_sub(begin) {
        badges.resize(len, 0);
        if !game.mem.read(begin, &mut badges) {
            badges.clear();
        }
    }
    let mut tokens = Vec::new();
    let begin = word(&data, at(NODE_MODS));
    let end = word(&data, at(NODE_MODS) + 8);
    if let Some(len @ 8..=256) = end.checked_sub(begin).filter(|len| len.is_multiple_of(8)) {
        let mut raw = [0; 256];
        if game.mem.read(begin, &mut raw[..len]) {
            tokens.extend(
                raw[..len]
                    .chunks_exact(8)
                    .map(|pair| [dword(pair, 0), dword(pair, 4)]),
            );
        }
    }
    let mut badge_widgets = Vec::new();
    let mut content_labels = Vec::new();
    if let Some((first, count)) = game
        .child(address, 0)
        .and_then(|layer| game.child(layer, 0))
        .and_then(|content| game.mem.vector(content + UI_CHILDREN, 8, 64))
    {
        for index in 0..count {
            let Some(widget) = game.mem.pointer(first + index * 8) else {
                continue;
            };
            if let Some(id) = game.mem.u32(widget + 0x170) {
                badge_widgets.push(id);
            }
            if let Some(text) = game
                .mem
                .pointer(widget + 0x278)
                .and_then(|text| game.mem.utf16(text, 128))
                .filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
            {
                content_labels.push(text);
            }
        }
    }
    let reward = (id == PLAYER_HIDEOUT)
        .then(|| Reward::read(game, address, node_shift))
        .flatten();
    Some(Node {
        widget,
        grid: grid(&data, at(NODE_GRID)),
        id,
        name,
        biome: data[at(NODE_BIOME)],
        state: State::from(data[at(NODE_STATUS)]),
        badges,
        badge_widgets,
        content_labels,
        tokens,
        reward,
    })
}

pub fn grid(data: &[u8], offset: usize) -> Grid {
    [dword(data, offset) as i32, dword(data, offset + 4) as i32]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completed_bit_takes_priority_over_accessible_bit() {
        assert_eq!(State::from(0b11), State::Completed);
        assert_eq!(State::from(0b01), State::Accessible);
        assert_eq!(State::from(0b100), State::Locked);
    }

    #[test]
    fn steam_atlas_reads_hideout_and_route_from_the_updated_layout() {
        fn utf16(text: &str) -> [u16; 128] {
            let mut buffer = [0; 128];
            for (unit, value) in buffer.iter_mut().zip(text.encode_utf16()) {
                *unit = value;
            }
            buffer
        }

        let game = Game::steam_layout_fixture();
        let id = utf16(PLAYER_HIDEOUT);
        let name = utf16("Apex of Divinity Hideout");
        let area_row = [id.as_ptr() as usize, name.as_ptr() as usize];
        let reward_id = utf16("CurrencyModValuesx1");
        let reward_name = utf16("1x Divine Orb");
        let mut reward_row = [0; 0x38];
        reward_row[..8].copy_from_slice(&(reward_id.as_ptr() as usize).to_le_bytes());
        reward_row[0x1e..0x26].copy_from_slice(&(reward_name.as_ptr() as usize).to_le_bytes());

        let mut node = [0_u8; 0x450];
        let address = node.as_ptr() as usize;
        node[8..16].copy_from_slice(&address.to_le_bytes());
        node[UI_FLAGS..UI_FLAGS + 4].copy_from_slice(&0x5426f3_u32.to_le_bytes());
        node[0x320..0x328].copy_from_slice(&(area_row.as_ptr() as usize).to_le_bytes());
        node[0x348..0x34c].copy_from_slice(&46_i32.to_le_bytes());
        node[0x34c..0x350].copy_from_slice(&44_i32.to_le_bytes());
        node[0x357] = 1;
        node[0x3f8..0x400].copy_from_slice(&(reward_row.as_ptr() as usize).to_le_bytes());
        let children = [address];
        let edge = [0_u32, 46, 44, 49, 45];
        let edge_start = edge.as_ptr() as usize;
        let edge_end = edge_start + std::mem::size_of_val(&edge);
        let mut panel = [0_usize; 0x600 / 8];
        panel[0x5e8 / 8..][..3].copy_from_slice(&[edge_start, edge_end, edge_end]);
        std::hint::black_box((
            &id,
            &name,
            &area_row,
            &reward_id,
            &reward_name,
            &reward_row,
            &node,
            &edge,
            &panel,
        ));
        let snapshot = Snapshot::read(
            &game,
            Panel {
                address: panel.as_ptr() as usize,
                world_ui: 0,
                children: children.as_ptr() as usize,
                count: children.len(),
            },
        )
        .unwrap();
        let hideout = &snapshot.nodes[0];
        assert_eq!(hideout.grid, [46, 44]);
        assert_eq!(hideout.id, PLAYER_HIDEOUT);
        assert_eq!(hideout.name, "Apex of Divinity Hideout");
        assert_eq!(hideout.state, State::Accessible);
        assert_eq!(hideout.reward.as_ref().unwrap().label(), "Divine Orb ×1");
        assert_eq!(snapshot.edges, [[[46, 44], [49, 45]]]);
    }
}
