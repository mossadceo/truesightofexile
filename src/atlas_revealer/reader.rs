use std::collections::HashMap;

use crate::{
    display::Bounds,
    game::{Game, WorldSession, float},
    memory::{dword, word},
    offsets::{
        IN_GAME_CONTROLLER_UI, UI_CHILDREN, UI_FLAGS, UI_MODIFIER, UI_MULTIPLIER, UI_PARENT,
        UI_POSITION, UI_SCALE_INDEX, UI_SIZE,
    },
};

pub type Grid = [i32; 2];
pub type Rect = ([f32; 2], [f32; 2]);

const STEAM_DESKTOP_WORLD_PATHS: &[&[usize]] = &[&[23], &[22]];
const CONTROLLER_WORLD_PATH: &[usize] = &[17, 2, 3, 0];
const CONTROLLER_ALTERNATE_WORLD_PATH: &[usize] = &[16, 2, 3, 0];
const PANEL_EDGES: usize = 0x590;
const PANEL_LINE_MODE: usize = 0x61f;
const NODE_MAP_DATA: usize = 0x310;
const NODE_WORLD_AREA: usize = 0x320;
const NODE_GRID: usize = 0x348;
const NODE_BIOME: usize = 0x356;
const NODE_STATUS: usize = 0x357;
const NODE_RECRUIT: usize = 0x369; // ConquerorsAtlasRecruits index, including locked nodes
const NODE_MODS: usize = 0x390;
const NODE_BADGES: usize = 0x3a8;

const VISIBLE: u32 = 0x800;
const MAX_CHILDREN: usize = 65_536;
const MAX_EDGES: usize = 4 * MAX_CHILDREN;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Panel {
    pub address: usize,
    pub world_ui: usize,
    pub(super) shift: usize,
    children: usize,
    pub count: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PanelState {
    Unavailable,
    Closed,
    Loading,
    Ready(Panel),
}

impl Panel {
    #[cfg(any(test, feature = "diagnostics"))]
    pub(super) fn fixture() -> Self {
        Self {
            address: 1,
            world_ui: 2,
            shift: 0,
            children: 3,
            count: 4,
        }
    }

    pub fn find(game: &Game, session: WorldSession) -> Option<Self> {
        match Self::observe(game, session) {
            PanelState::Ready(panel) => Some(panel),
            _ => None,
        }
    }

    pub fn observe(game: &Game, session: WorldSession) -> PanelState {
        let mut state = PanelState::Unavailable;
        let desktop = crate::offsets::IN_GAME_UI;
        let desktop_paths = STEAM_DESKTOP_WORLD_PATHS;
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
            let Some(address) = address else { continue };
            match game.ui_visibility(address) {
                Some(true) => state = PanelState::Loading,
                Some(false) => {
                    if state == PanelState::Unavailable {
                        state = PanelState::Closed;
                    }
                    continue;
                }
                None => continue,
            }
            // A visible panel owns the screen before its child vector is ready.
            // Continue checking alternative layouts for a complete one.
            let Some((children, count)) = game.mem.vector(address + UI_CHILDREN, 8, MAX_CHILDREN)
            else {
                continue;
            };
            if count > 0 {
                let shift = panel_shift(game, address);
                return PanelState::Ready(Self {
                    address,
                    world_ui,
                    shift,
                    children,
                    count,
                });
            }
        }
        state
    }

    pub fn ritual(self, game: &Game) -> Option<bool> {
        game.mem
            .array::<1>(self.address + self.shift + PANEL_LINE_MODE)
            .map(|[mode]| mode != 0)
    }

    pub(super) fn contains_snapshot(self, previous: Self) -> bool {
        self.address == previous.address
            && self.world_ui == previous.world_ui
            && self.shift == previous.shift
            && self.count >= previous.count
    }
}

// Adjacent layouts overlap by two pointers. The preceding field and the
// real vector start can look like a much larger vector of unrelated data.
fn edge_vector(game: &Game, address: usize) -> Option<(usize, usize)> {
    let (start, count) = game.mem.vector(address, 20, MAX_EDGES)?;
    let mut sample = [0; 20 * 8];
    let bytes = &mut sample[..count.min(8) * 20];
    if bytes.is_empty() || !game.mem.read(start, bytes) {
        return None;
    }
    let nearby = bytes
        .as_chunks::<20>()
        .0
        .iter()
        .filter(|&edge| {
            let a = grid(edge, 4);
            let b = grid(edge, 12);
            a != b && a[0].abs_diff(b[0]) <= 32 && a[1].abs_diff(b[1]) <= 32
        })
        .count();
    (nearby * 2 > count.min(8)).then_some((start, count))
}

fn panel_shift(game: &Game, address: usize) -> usize {
    // The newer panel stores the link vector at 0x648, after the 68-byte
    // Ritual candidate rows at 0x630. Keep older layouts for other clients.
    [0xb8, 0x68, 0x60, 0x58]
        .into_iter()
        .find(|shift| edge_vector(game, address + PANEL_EDGES + shift).is_some())
        .unwrap_or(0x60)
}

#[derive(Clone, Copy, Eq, PartialEq)]
#[cfg_attr(feature = "diagnostics", derive(serde::Serialize, serde::Deserialize))]
pub struct Widget {
    #[cfg_attr(feature = "diagnostics", serde(skip))]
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
#[cfg_attr(feature = "diagnostics", derive(serde::Serialize, serde::Deserialize))]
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
#[cfg_attr(feature = "diagnostics", derive(serde::Serialize, serde::Deserialize))]
pub struct Node {
    pub widget: Widget,
    pub grid: Grid,
    pub id: String,
    pub name: String,
    pub biome: u8,
    pub state: State,
    pub badges: Vec<u8>,
    pub badge_widgets: Vec<u32>,
    #[cfg_attr(
        feature = "diagnostics",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub recruit_row: Option<u8>,
    pub content_labels: Vec<String>,
    pub tokens: Vec<[u32; 2]>,
}

#[cfg_attr(feature = "diagnostics", derive(serde::Serialize, serde::Deserialize))]
pub struct Snapshot {
    pub nodes: Vec<Node>,
    // None means unreadable or still loading. Older captures store an array.
    pub edges: Option<Vec<[Grid; 2]>>,
    #[cfg_attr(feature = "diagnostics", serde(default))]
    pub unread_nodes: usize,
}

fn read_edges(game: &Game, panel: Panel, has_origin: bool) -> Option<Vec<[Grid; 2]>> {
    let address = panel.address + panel.shift + PANEL_EDGES;
    let Some((start, count)) = edge_vector(game, address) else {
        // A structurally valid, empty vector is distinct from a failed read.
        return game
            .mem
            .vector(address, 20, MAX_EDGES)
            .filter(|&(_, count)| count == 0)
            .map(|_| Vec::new());
    };
    let mut bytes = vec![0; count * 20];
    if !game.mem.read(start, &mut bytes) {
        return None;
    }
    let mut edges = Vec::with_capacity(count);
    for edge in bytes.as_chunks::<20>().0 {
        let from = grid(edge, 4);
        let to = grid(edge, 12);
        if from != to && (to != [0, 0] || has_origin) {
            edges.push([from.min(to), from.max(to)]);
        }
    }
    edges.sort_unstable();
    edges.dedup();
    Some(edges)
}

impl Snapshot {
    pub fn links(&self) -> &[[Grid; 2]] {
        self.edges.as_deref().unwrap_or_default()
    }

    pub fn read(game: &Game, panel: Panel) -> Option<Self> {
        #[cfg(feature = "diagnostics")]
        let _perf = super::perf::read_scope("snapshot");
        let mut snapshot = Self {
            nodes: Vec::new(),
            edges: None,
            unread_nodes: 0,
        };
        let mut addresses = vec![0; panel.count * 8];
        if !game.mem.read(panel.children, &mut addresses) {
            return None;
        }
        let mut rows = Rows::default();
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
                if let Some(node) = read_node(game, widget, &mut rows) {
                    snapshot.nodes.push(node);
                } else {
                    snapshot.unread_nodes += 1;
                }
            }
        }
        if snapshot.nodes.is_empty() {
            return None;
        }
        snapshot.edges = read_edges(
            game,
            panel,
            snapshot.nodes.iter().any(|node| node.grid == [0, 0]),
        );
        // Panning can append a block (and reallocate the vector) during a read.
        // Accept an unchanged prefix, never a reordered or recycled set of widgets.
        let (current, count) = game
            .mem
            .vector(panel.address + UI_CHILDREN, 8, MAX_CHILDREN)?;
        let mut check = vec![0; addresses.len()];
        (count >= panel.count && game.mem.read(current, &mut check) && check == addresses)
            .then_some(snapshot)
    }
}

// Rows are shared by many nodes. Keep the cache local to one snapshot so a
// world transition or language change cannot reuse a stale record.
#[derive(Default)]
struct Rows {
    areas: HashMap<usize, (String, String)>,
    maps: HashMap<usize, usize>,
}

impl Rows {
    fn area(&mut self, game: &Game, row: usize) -> &(String, String) {
        self.areas.entry(row).or_insert_with(|| {
            let text = |offset| {
                row.checked_add(offset)
                    .and_then(|at| game.mem.pointer(at))
                    .and_then(|address| game.mem.utf16(address, 128))
                    .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
                    .unwrap_or_default()
            };
            (text(0), text(8))
        })
    }
}

fn read_node(game: &Game, widget: Widget, rows: &mut Rows) -> Option<Node> {
    let address = widget.address;
    let data = game
        .mem
        .array::<{ NODE_BADGES + 16 - NODE_MAP_DATA }>(address + NODE_MAP_DATA)?;
    let map = word(&data, 0);
    let at = |offset| offset - NODE_MAP_DATA;
    let map_area = *rows
        .maps
        .entry(map)
        .or_insert_with(|| game.mem.pointer(map).unwrap_or_default());
    let area = word(&data, at(NODE_WORLD_AREA));
    let (mut id, mut name) = rows.area(game, area).clone();
    if map_area != area && map_area != 0 {
        let (kind, fallback) = rows.area(game, map_area);
        if !kind.is_empty() {
            id.clone_from(kind);
        }
        if name.is_empty() {
            name.clone_from(fallback);
        }
    }
    if name.is_empty() {
        name.clone_from(&id);
    }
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
                    .as_chunks::<8>()
                    .0
                    .iter()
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

    Some(Node {
        recruit_row: (id == super::recruits::OUTPOST).then(|| data[at(NODE_RECRUIT)]),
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
    fn atlas_links_after_ritual_candidates_support_negative_coordinates() {
        let game = Game::steam_layout_fixture();
        let edge = [0_i32, -57, 166, -55, 165];
        let range = edge.as_ptr_range();
        let mut panel = [0_usize; 0x700 / 8];
        panel[0x648 / 8..][..3].copy_from_slice(&[
            range.start as usize,
            range.end as usize,
            range.end as usize,
        ]);
        std::hint::black_box((&edge, &panel));
        let address = panel.as_ptr() as usize;
        let shift = panel_shift(&game, address);
        assert_eq!(shift, 0xb8);
        let panel = Panel {
            address,
            shift,
            ..Panel::fixture()
        };
        assert_eq!(
            read_edges(&game, panel, false).unwrap(),
            [[[-57, 166], [-55, 165]]]
        );
    }

    #[test]
    fn steam_atlas_reads_map_node_and_route_from_the_updated_layout() {
        fn utf16(text: &str) -> [u16; 128] {
            let mut buffer = [0; 128];
            for (unit, value) in buffer.iter_mut().zip(text.encode_utf16()) {
                *unit = value;
            }
            buffer
        }

        let game = Game::steam_layout_fixture();
        let id = utf16("MapCanal");
        let name = utf16("Canal");
        let kind_row = [id.as_ptr() as usize, 0];
        let map_row = [kind_row.as_ptr() as usize];
        let area_id = utf16("CanalArea");
        let area_row = [area_id.as_ptr() as usize, name.as_ptr() as usize];

        let mut node = [0_u8; 0x450];
        let address = node.as_ptr() as usize;
        node[8..16].copy_from_slice(&address.to_le_bytes());
        node[UI_FLAGS..UI_FLAGS + 4].copy_from_slice(&0x5426f3_u32.to_le_bytes());
        node[0x310..0x318].copy_from_slice(&(map_row.as_ptr() as usize).to_le_bytes());
        node[0x320..0x328].copy_from_slice(&(area_row.as_ptr() as usize).to_le_bytes());
        node[0x348..0x34c].copy_from_slice(&46_i32.to_le_bytes());
        node[0x34c..0x350].copy_from_slice(&44_i32.to_le_bytes());
        node[0x357] = 1;
        let mods = [[19259_u32, 1]];
        let badges = [6_u8, 68];
        for (offset, start, len) in [
            (0x390, mods.as_ptr() as usize, 8),
            (0x3a8, badges.as_ptr() as usize, 2),
        ] {
            node[offset..offset + 8].copy_from_slice(&start.to_le_bytes());
            node[offset + 8..offset + 16].copy_from_slice(&(start + len).to_le_bytes());
        }

        let children = [address, 0];
        let edge = [0_u32, 46, 44, 49, 45];
        let edge_start = edge.as_ptr() as usize;
        let edge_end = edge_start + std::mem::size_of_val(&edge);
        let mut panel = [0_usize; 0x700 / 8];
        let range = children.as_ptr_range();
        panel[UI_CHILDREN / 8..][..3].copy_from_slice(&[
            range.start as usize,
            range.end as usize,
            range.end as usize,
        ]);
        panel[0x5e8 / 8..][..3].copy_from_slice(&[edge_start, edge_end, edge_end]);
        std::hint::black_box((
            &id, &kind_row, &map_row, &area_id, &children, &name, &area_row, &node, &edge, &panel,
        ));
        let snapshot = Snapshot::read(
            &game,
            Panel {
                address: panel.as_ptr() as usize,
                world_ui: 0,
                shift: 0x58,
                children: children.as_ptr() as usize,
                count: children.len(),
            },
        )
        .unwrap();
        #[cfg(feature = "diagnostics")]
        {
            let bytes = serde_json::to_vec(&snapshot).unwrap();
            assert!(!String::from_utf8_lossy(&bytes).contains("address"));
            let copy: Snapshot = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(copy.edges, snapshot.edges);
            assert_eq!(copy.nodes[0].widget.address, 0);

            assert_eq!(copy.nodes[0].grid, snapshot.nodes[0].grid);
        }
        let map_node = &snapshot.nodes[0];
        assert_eq!(map_node.grid, [46, 44]);
        assert_eq!(map_node.id, "MapCanal");
        assert_eq!(map_node.name, "Canal");
        assert_eq!(map_node.state, State::Accessible);
        assert_eq!(map_node.badges, badges);
        assert_eq!(map_node.tokens, mods);

        let recruit_id = utf16(crate::atlas_revealer::recruits::OUTPOST);
        let recruit_kind = [recruit_id.as_ptr() as usize, 0];
        let recruit_map = [recruit_kind.as_ptr() as usize];
        let mut outpost = node;
        outpost[0x310..0x318].copy_from_slice(&(recruit_map.as_ptr() as usize).to_le_bytes());
        outpost[0x369] = 107;
        let widget = Widget {
            address: outpost.as_ptr() as usize,
            index: 0,
        };
        let recruit = read_node(&game, widget, &mut Rows::default()).unwrap();
        assert_eq!(recruit.recruit_row, Some(107));
        assert_eq!(
            recruit
                .recruit_row
                .and_then(crate::atlas_revealer::recruits::troop),
            Some(51)
        );

        assert_eq!(snapshot.links(), [[[46, 44], [49, 45]]]);

        let prefix = Panel {
            address: panel.as_ptr() as usize,
            world_ui: 0,
            shift: 0x58,
            children: children.as_ptr() as usize,
            count: 1,
        };
        assert_eq!(Snapshot::read(&game, prefix).unwrap().nodes.len(), 1);
        assert!(Panel { count: 2, ..prefix }.contains_snapshot(prefix));
        assert!(!prefix.contains_snapshot(Panel { count: 2, ..prefix }));
        assert_eq!(panel_shift(&game, prefix.address), 0x58);
        panel[0x5e8 / 8..][..4].copy_from_slice(&[0, edge_start, edge_end, edge_end]);
        std::hint::black_box(&panel);
        let shift = panel_shift(&game, prefix.address);
        assert_eq!(shift, 0x60);
        let updated = Snapshot::read(
            &game,
            Panel {
                shift,
                count: 2,
                ..prefix
            },
        )
        .unwrap();
        assert_eq!(updated.edges, snapshot.edges);
        // A larger, structurally valid decoy immediately precedes the real links.
        let mut storage = [0_u32; 55];
        storage[50..].copy_from_slice(&edge);
        let base = storage.as_ptr() as usize;
        panel[0x5f0 / 8..][..4].copy_from_slice(&[base, base + 200, base + 220, base + 220]);
        std::hint::black_box((&storage, &panel));
        assert!(edge_vector(&game, prefix.address + 0x5f0).is_none());
        let shift = panel_shift(&game, prefix.address);
        assert_eq!(shift, 0x68);
        let current = Snapshot::read(&game, Panel { shift, ..prefix }).unwrap();
        assert_eq!(current.edges, snapshot.edges);
        panel[0x5f0 / 8..][..4].fill(0);
        let shift = panel_shift(&game, prefix.address);
        std::hint::black_box(&panel);
        let loading = Snapshot::read(
            &game,
            Panel {
                shift,
                count: 2,
                ..prefix
            },
        )
        .unwrap();
        assert!(loading.edges.is_none());
        assert_eq!(loading.nodes.len(), 1);
        panel[0x5f0 / 8..][..3].fill(edge_start);
        std::hint::black_box(&panel);
        let empty = Snapshot::read(
            &game,
            Panel {
                shift: 0x60,
                ..prefix
            },
        )
        .unwrap();
        assert_eq!(empty.edges, Some(Vec::new()));
        let old_children = [0, address];
        assert!(
            Snapshot::read(
                &game,
                Panel {
                    children: old_children.as_ptr() as usize,
                    count: 2,
                    ..prefix
                }
            )
            .is_none()
        );
    }
}
