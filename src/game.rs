#[cfg(feature = "diagnostics")]
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

use crate::{
    memory::{Memory, dword, pointer, word},
    offsets::*,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Position {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Other,
    Landmark,
    Waypoint,
    Checkpoint,
    Exit,
    Quest,
    BossArena,
    Boss,
}

impl Kind {
    pub fn style(self) -> &'static str {
        match self {
            Self::Other => "other",
            Self::Landmark => "landmark",
            Self::Waypoint => "waypoint",
            Self::Checkpoint => "checkpoint",
            Self::Exit => "exit",
            Self::Quest => "quest",
            Self::BossArena => "boss_arena",
            Self::Boss => "boss",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Point {
    pub id: usize,
    pub position: Position,
    pub kind: Kind,
    pub name: String,
    pub style: String,
    pub sockets: Option<u32>,
    motion: Option<(usize, usize)>,
}

const TERRAIN_POINT_FLAG: usize = 1 << 31;

impl Point {
    pub fn is_terrain_derived(&self) -> bool {
        self.id & TERRAIN_POINT_FLAG != 0
    }

    #[cfg(test)]
    pub(crate) fn fixture(id: usize, position: Position, kind: Kind) -> Self {
        Self {
            id,
            position,
            kind,
            name: String::new(),
            style: kind.style().into(),
            sockets: None,
            motion: None,
        }
    }

    pub fn motion_key(&self) -> Option<(usize, usize, usize)> {
        self.motion
            .map(|(entity, render)| (self.id, entity, render))
    }
}

pub struct Grid {
    pub width: usize,
    pub height: usize,
    pub walkable: Vec<u8>,
    pub tile_heights: Vec<f32>,
    pub sub_heights: Vec<i8>,
}

impl Grid {
    fn contains_entity(&self, position: Position) -> bool {
        // Dialogue-only entities can have a valid Render component at the
        // uninitialised origin. They should never become route destinations.
        self.contains(position) && (position.x != 0.0 || position.y != 0.0)
    }

    pub fn tile_count(&self) -> usize {
        (self.width / TILE_CELLS) * (self.height / TILE_CELLS)
    }

    pub fn contains(&self, position: Position) -> bool {
        position.x >= 0.0
            && position.y >= 0.0
            && position.x < self.width as f32
            && position.y < self.height as f32
    }

    pub fn at(&self, [x, y]: [usize; 2]) -> Position {
        let gx = x.min(self.width - 1);
        let gy = y.min(self.height - 1);
        let tile_x = gx / TILE_CELLS;
        let tile_y = gy / TILE_CELLS;
        let z = self
            .tile_heights
            .get(tile_y * (self.width / TILE_CELLS) + tile_x)
            .copied()
            .unwrap_or(0.0)
            - self
                .sub_heights
                .get(gy * self.width + gx)
                .copied()
                .unwrap_or_default() as f32
                * 7.8125;
        Position {
            x: x as f32,
            y: y as f32,
            z,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldSession {
    pub state: usize,
    pub area: usize,
    pub hash: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Session {
    pub world: WorldSession,
    pub render: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScanOptions {
    pub hide_sleeping: bool,
    pub auto_coop: bool,
    pub supplies_chest: bool,
}

#[derive(Default, Clone)]
pub struct Area {
    pub code: String,
    #[cfg(feature = "diagnostics")]
    pub name: String,
    pub hub: bool,
}

fn is_hub(code: &str, town: bool) -> bool {
    let code = code.to_ascii_lowercase();
    town || matches!(code.as_str(), "heisthub" | "kalguuransettlersleague")
        || code.contains("hideout") && !code.contains("map")
}

pub struct Game {
    pub mem: Memory,
    slot: usize,

    rotation: Option<([u8; 9], [u8; 27])>,
    #[cfg(feature = "diagnostics")]
    client: String,
}

fn boss_signal(path: &str, icon: &str) -> bool {
    let path = path.split('@').next().unwrap_or(path).trim_end();
    !matches!(
        path,
        "metadata/monsters/chawmongrel/chawmongrelleashboss"
            | "metadata/monsters/skeletonsoldier/rusted/rustedsoldieronehandswordboss"
            | "metadata/monsters/skeletonsoldier/rusted/rustedsoldieronehandswordshieldboss_"
    ) && (path.contains("boss") || path.contains("/pinnacle/") || icon.contains("boss"))
}

#[cfg(feature = "diagnostics")]
pub fn client_digest(image: &[u8]) -> String {
    hex::encode(Sha256::digest(image))
}

impl Game {
    #[cfg(test)]
    pub(crate) fn steam_layout_fixture() -> Self {
        Self {
            mem: Memory::current_process(),
            slot: 0,

            rotation: None,
            #[cfg(feature = "diagnostics")]
            client: String::new(),
        }
    }

    pub fn attach(pid: u32) -> Result<Self, Box<dyn std::error::Error>> {
        let (mem, base, image) = Memory::open(pid)?;
        let (rva, _) = signature(&image, STATES_PATTERN, 3, 3)
            .ok_or("Game state signature missing or ambiguous")?;
        let rotation =
            signature(&image, ROTATION_PATTERN, 17, 52).and_then(|(selector, matrix)| {
                let selector = mem.array::<9>(base + selector)?;
                let matrix = mem.array::<27>(base + matrix)?;
                selector
                    .iter()
                    .all(|&x| x <= 8)
                    .then_some((selector, matrix))
            });
        Ok(Self {
            mem,
            slot: base + rva,

            rotation,
            #[cfg(feature = "diagnostics")]
            client: client_digest(&image),
        })
    }

    #[cfg(feature = "diagnostics")]
    pub fn diagnostic_client(&self) -> &str {
        &self.client
    }

    fn active_game_state(&self) -> Option<usize> {
        let root = self.mem.pointer(self.slot)?;
        let state = self.mem.pointer(root + IN_GAME_SLOT)?;
        let (states, count) = self.mem.vector(root + STATE_VECTOR, 8, 32)?;
        let escape = self.mem.pointer(root + ESCAPE_STATE_SLOT);
        let active = (0..count)
            .filter_map(|i| self.mem.pointer(states + i * 8))
            .any(|visible| visible == state || escape == Some(visible));
        active.then_some(state)
    }

    pub(crate) fn world_unallocated(&self) -> bool {
        let Some(root) = self.mem.pointer(self.slot) else {
            return false;
        };
        self.mem.array::<8>(root + IN_GAME_SLOT) == Some([0; 8])
            && self
                .mem
                .vector(root + STATE_VECTOR, 8, 32)
                .is_some_and(|(_, count)| count > 0)
    }

    /// Atlas and the passive tree belong to the world UI. Player telemetry
    /// can be temporarily unavailable while that UI is still valid.
    pub fn world(&self) -> Option<WorldSession> {
        let state = self.active_game_state()?;
        let area = self.mem.pointer(state + IN_GAME_AREA)?;
        Some(WorldSession {
            state,
            area,
            hash: self.area_hash(area)?,
        })
    }

    pub fn session(&self) -> Option<Session> {
        self.player_session(self.world()?)
    }

    pub fn player_session(&self, world: WorldSession) -> Option<Session> {
        let player = self.mem.pointer(world.area + LOCAL_PLAYER)?;
        let components = self.components(player, &["Render", "Player"])?;
        let [Some(render), Some(_)] = components else {
            return None;
        };
        self.position(render)?;
        Some(Session { world, render })
    }

    pub fn is_current(&self, session: WorldSession) -> bool {
        self.active_game_state() == Some(session.state)
            && self.mem.pointer(session.state + IN_GAME_AREA) == Some(session.area)
            && self.area_hash(session.area) == Some(session.hash)
    }

    fn area_hash(&self, area: usize) -> Option<u32> {
        self.mem.u32(area + AREA_HASH)
    }

    #[cfg(feature = "diagnostics")]
    pub fn tile_paths(&self, session: Session) -> Option<Vec<String>> {
        let tiles = self.tile_data(session)?;
        let files: HashSet<_> = tiles
            .as_chunks::<TILE_STRIDE>()
            .0
            .iter()
            .map(|tile| word(tile, 8))
            .filter(|&p| pointer(p))
            .collect();
        let mut paths: Vec<_> = files
            .into_iter()
            .filter_map(|file| self.mem.wstring(file + 8))
            .collect();
        paths.sort();
        Some(paths)
    }

    pub fn tile_data(&self, session: Session) -> Option<Vec<u8>> {
        let (start, count) = self.mem.vector(
            session.world.area + TERRAIN + TILE_VECTOR,
            TILE_STRIDE,
            131_072,
        )?;
        let mut tiles = vec![0; count * TILE_STRIDE];
        self.mem.read(start, &mut tiles).then_some(tiles)
    }

    pub fn area(&self, session: WorldSession) -> Option<Area> {
        let row = self.mem.pointer(session.area + 0xa8)?;
        let code = self.mem.utf16(self.mem.pointer(row)?, 64)?;
        let _name = self.mem.utf16(self.mem.pointer(row + 8)?, 128)?;
        let town = self.mem.array::<1>(row + WORLD_AREA_IS_TOWN)? == [1];
        let hub = is_hub(&code, town);
        (!code.is_empty()).then_some(Area {
            code,
            #[cfg(feature = "diagnostics")]
            name: _name,
            hub,
        })
    }

    pub fn position(&self, render: usize) -> Option<Position> {
        const HEIGHT_OFFSET: usize = RENDER_HEIGHT - RENDER_POSITION;
        let data = self
            .mem
            .array::<{ HEIGHT_OFFSET + 4 }>(render + RENDER_POSITION)?;
        let x = float(&data, 0) / GRID_TO_WORLD;
        let y = float(&data, 4) / GRID_TO_WORLD;
        let z = float(&data, HEIGHT_OFFSET);
        (x.is_finite() && y.is_finite() && z.is_finite()).then_some(Position { x, y, z })
    }

    pub fn refresh_position(&self, point: &mut Point, grid: &Grid) -> bool {
        let Some((entity, render)) = point.motion else {
            return false;
        };
        if self.mem.u32(entity + ENTITY_ID) != Some(point.id as u32) {
            return false;
        }
        let Some(position) = self
            .position(render)
            .filter(|&position| grid.contains_entity(position))
        else {
            return false;
        };
        let changed = point.position != position;
        point.position = position;
        changed
    }

    pub fn terrain(&self, session: Session, tiles: &[[u8; TILE_STRIDE]]) -> Option<Grid> {
        let terrain = session.world.area + TERRAIN;
        let dimensions = self.mem.array::<16>(terrain + TILES)?;
        let cols = word(&dimensions, 0).checked_mul(TILE_CELLS)?;
        let height = word(&dimensions, 8).checked_mul(TILE_CELLS)?;
        let stride = self.mem.u32(terrain + BYTES_PER_ROW)? as usize;
        let (start, bytes) = self
            .mem
            .vector(terrain + WALKABLE_VECTOR, 1, 32 * 1024 * 1024)?;
        if cols == 0
            || height == 0
            || cols.div_ceil(2) != stride
            || height.checked_mul(stride)? != bytes
        {
            return None;
        }
        let mut raw = vec![0; bytes];
        if !self.mem.read(start, &mut raw) {
            return None;
        }
        let walkable = unpack_walkable(&raw, cols, height);
        drop(raw);
        let multiplier = self
            .mem
            .array::<2>(terrain + BYTES_PER_ROW + 4)
            .map(i16::from_le_bytes)
            .unwrap_or(0) as f32;
        let tiles = if tiles.len() == (cols / TILE_CELLS) * (height / TILE_CELLS) {
            tiles
        } else {
            &[]
        };
        let tile_heights = tiles
            .iter()
            .map(|tile| {
                let height = i16::from_le_bytes([tile[0x30], tile[0x31]]) as f32;
                height * multiplier * -7.8125
            })
            .collect();
        let mut sub_heights = Vec::new();
        if let Some((selector, matrix)) = self.rotation
            && !tiles.is_empty()
        {
            sub_heights.resize(cols * height, 0);
            let mut cache = HashMap::new();
            for (i, tile) in tiles.iter().enumerate() {
                let address = word(tile, 0);
                let heights = cache.entry((address, tile[0x36])).or_insert_with(|| {
                    let (start, size) = self.mem.vector(address, 1, TILE_CELLS * TILE_CELLS)?;
                    let mut bytes = vec![0; size];
                    if !self.mem.read(start, &mut bytes) {
                        return None;
                    }
                    let rotation = *selector.get(tile[0x36] as usize)? as usize * 3;
                    let [swap, rx, ry] = matrix[rotation..rotation + 3].try_into().ok()?;
                    if swap > 1 || rx > 1 || ry > 1 {
                        return None;
                    }
                    let mut values = [0; TILE_CELLS * TILE_CELLS];
                    for y in 0..TILE_CELLS {
                        for x in 0..TILE_CELLS {
                            let coords = [TILE_CELLS - 1 - x, x, TILE_CELLS - 1 - y, y];
                            let u = coords[(swap * 2 + rx) as usize];
                            let v = coords[((1 - swap) * 2 + ry) as usize];
                            values[y * TILE_CELLS + x] = subtile_height(&bytes, v * TILE_CELLS + u);
                        }
                    }
                    Some(values)
                });
                if let Some(values) = heights {
                    let col = (i % (cols / TILE_CELLS)) * TILE_CELLS;
                    let row = (i / (cols / TILE_CELLS)) * TILE_CELLS;
                    for y in 0..TILE_CELLS {
                        let start = (row + y) * cols + col;
                        sub_heights[start..start + TILE_CELLS]
                            .copy_from_slice(&values[y * TILE_CELLS..(y + 1) * TILE_CELLS]);
                    }
                }
            }
        }
        Some(Grid {
            width: cols,
            height,
            walkable,
            tile_heights,
            sub_heights,
        })
    }

    pub fn points(&self, session: Session, grid: &Grid, options: ScanOptions) -> Vec<Point> {
        let mut points = Vec::new();
        let mut entities = HashSet::new();
        #[cfg(feature = "diagnostics")]
        let mut scan = crate::bug_reports::EntityScan::default();
        let coop = options.auto_coop
            && self
                .map_layout(session)
                .is_some_and(|(_, _, controller)| controller);
        let encounters = self
            .area(session.world)
            .and_then(|area| crate::radar_encounters::for_area(&area.code));
        let entity_maps = ENTITY_MAPS;
        for (map, offset) in entity_maps.into_iter().enumerate() {
            let only_bosses = map != 0 && options.hide_sleeping;
            if only_bosses && encounters.is_none() && !options.supplies_chest {
                break;
            }
            let Some(head) = self.mem.pointer(session.world.area + offset) else {
                continue;
            };
            let Some(size) = self.mem.u32(session.world.area + offset + 8) else {
                continue;
            };
            #[cfg(feature = "diagnostics")]
            {
                scan.tables[map] = Some(size);
            }
            if size == 0 || size > 100_000 {
                continue;
            }
            let Some(root) = self.mem.pointer(head + 8) else {
                continue;
            };
            let mut pending = vec![root];
            let mut seen = HashSet::new();
            while let Some(node) = pending.pop() {
                if node == head || !pointer(node) || !seen.insert(node) {
                    continue;
                }
                if seen.len() > size as usize + 128 {
                    break;
                }
                let Some(data) = self.mem.array::<48>(node) else {
                    continue;
                };
                if data[0x19] != 0 {
                    continue;
                }
                pending.extend([word(&data, 0), word(&data, 16)]);
                let id = dword(&data, 0x20);
                let entity = word(&data, 0x28);
                if id >= 0x4000_0000
                    || !pointer(entity)
                    || self.mem.u32(entity + ENTITY_ID) != Some(id)
                    || !entities.insert(id)
                {
                    continue;
                }
                if let Some(point) = self.entity_point(
                    id,
                    entity,
                    grid,
                    map != 0,
                    only_bosses,
                    encounters,
                    coop.then_some(session.render),
                    #[cfg(feature = "diagnostics")]
                    &mut scan,
                ) {
                    points.push(point);
                }
            }
        }
        #[cfg(feature = "diagnostics")]
        if self.is_current(session.world) {
            scan.record(session.world.hash, entities.len(), &points);
        }
        points
    }

    pub fn landmarks(
        &self,
        grid: &Grid,
        area_code: &str,
        tiles: &[[u8; TILE_STRIDE]],
        #[cfg(feature = "diagnostics")] session: Session,
    ) -> Vec<Point> {
        let cols = grid.width / TILE_CELLS;
        let mut catalog: HashMap<String, Vec<(u8, u8, &str, bool)>> = HashMap::new();
        for line in crate::resources::LANDMARKS.lines() {
            let [area, path, x, y, label, ref role @ ..] = line.split('\t').collect::<Vec<_>>()[..]
            else {
                continue;
            };
            let in_area = area
                .strip_suffix('*')
                .map_or(area == area_code, |prefix| area_code.starts_with(prefix));
            if in_area && let (Ok(x), Ok(y)) = (x.parse(), y.parse()) {
                catalog.entry(path.to_ascii_lowercase()).or_default().push((
                    x,
                    y,
                    label,
                    role == ["exit"],
                ));
            }
        }
        let mut paths = HashMap::new();
        let arena_anchors: HashMap<_, _> = crate::resources::TERRAIN_ANCHORS
            .lines()
            .filter_map(|line| {
                let [path, x, y, style] = line.split('\t').collect::<Vec<_>>()[..] else {
                    return None;
                };
                Some((
                    (
                        path.to_ascii_lowercase(),
                        x.parse::<u8>().ok()?,
                        y.parse::<u8>().ok()?,
                    ),
                    style,
                ))
            })
            .collect();
        let mut points = Vec::new();
        let encounters = crate::radar_encounters::for_area(area_code);
        let mut arena_tiles = std::collections::BTreeSet::new();
        let mut room_tiles = std::collections::BTreeSet::new();
        #[cfg(feature = "diagnostics")]
        let mut arena_candidates = std::collections::BTreeMap::new();
        for (index, tile) in tiles.iter().enumerate() {
            let file = word(tile, 8);
            if !pointer(file) {
                continue;
            }
            let path = paths
                .entry(file)
                .or_insert_with(|| self.mem.wstring(file + 8));
            let Some(path) = path else { continue };
            let lower = path.to_ascii_lowercase();
            let (tile_x, tile_y) = tile_anchor(tile);
            let cell = [
                (index % cols) * TILE_CELLS + 11,
                (index / cols) * TILE_CELLS + 11,
            ];
            let stem = path
                .rsplit('/')
                .next()
                .unwrap_or(path)
                .split('.')
                .next()
                .unwrap_or(path);
            let key = stem.to_ascii_lowercase();
            let has = |words: &[&str]| words.iter().any(|word| key.contains(word));
            let arena = arena_anchors.get(&(lower.clone(), tile_x, tile_y)).copied();
            let indexed_arena = encounters.is_some_and(|catalog| catalog.arena(&lower));
            let landmark = catalog.get(&lower).and_then(|anchors| {
                anchors
                    .iter()
                    .rev()
                    .find(|&&(x, y, _, _)| x == tile_x && y == tile_y)
            });
            let label = landmark.map(|entry| entry.2);
            #[cfg(feature = "diagnostics")]
            if (indexed_arena
                || arena == Some("boss_arena")
                || has(&["boss", "arena", "stronghold"]))
                && arena_candidates.len() < 64
            {
                arena_candidates
                    .entry((lower.clone(), tile_x, tile_y))
                    .or_insert((cell, arena, label));
            }
            let mut style = None;
            if encounters.is_some_and(|catalog| catalog.room_arena(&lower)) {
                room_tiles.insert(index);
            } else if indexed_arena {
                arena_tiles.insert(index);
            }
            let (kind, name) = if let Some(key) = arena {
                style = Some(key.to_owned());
                if key == "boss_arena" {
                    (Kind::BossArena, label.unwrap_or("Boss Arena").to_owned())
                } else {
                    (Kind::Landmark, label.unwrap_or("Stairs").to_owned())
                }
            } else if let Some(&(_, _, label, is_exit)) = landmark {
                let label_lower = label.to_ascii_lowercase();
                let kind = if is_exit {
                    Kind::Exit
                } else if label_lower.contains("waypoint") {
                    Kind::Waypoint
                } else if has(&["arena", "boss", "stronghold"]) || label_lower.contains("boss") {
                    Kind::BossArena
                } else if lower.contains("transition") {
                    Kind::Exit
                } else if area_code.starts_with("Map") || area_code.starts_with("Sanctum") {
                    Kind::Landmark
                } else {
                    Kind::Quest
                };
                (kind, label.to_owned())
            } else if [tile_x, tile_y] == [1, 1]
                && lower.starts_with(
                    "metadata/terrain/leagues/incursion/tiles/features/waygates/waygatedevice",
                )
            {
                style = Some("vaal_ruins".to_owned());
                (Kind::Landmark, "Vaal Ruins".to_owned())
            } else if [tile_x, tile_y] == [1, 1]
                && lower.starts_with("metadata/terrain/leagues/expedition/tiles/campaignrunes/")
            {
                style = Some("runestone".to_owned());
                (Kind::Quest, "Runestones".to_owned())
            } else if tile_x == 0 && tile_y == 0 && has(&["stairsup", "stairsdown", "stairway"]) {
                if area_code == "G2_9_2" && grid.walkable[cell[1] * grid.width + cell[0]] == 0 {
                    continue;
                }
                style = Some("stairs".to_owned());
                (Kind::Landmark, "Stairs".to_owned())
            } else if !indexed_arena
                && !catalog.contains_key(&lower)
                && tile_x == 0
                && tile_y == 0
                && has(&[
                    "bossarena",
                    "boss_arena",
                    "bossroom",
                    "boss_room",
                    "bossfight",
                ])
            {
                (Kind::BossArena, readable(stem))
            } else if tile_x == 0 && tile_y == 0 && has(&["quest", "obeliskofrust", "rustobelisk"])
            {
                (Kind::Quest, readable(stem))
            } else {
                continue;
            };
            let position = grid.at(cell);
            points.push(Point {
                id: index | TERRAIN_POINT_FLAG,
                position,
                kind,
                name,
                style: style.unwrap_or_else(|| kind.style().to_owned()),
                sockets: None,
                motion: None,
            });
        }
        for component in arena_components(arena_tiles, cols, 1)
            .into_iter()
            // shortcut: join nearby room slots until runtime room instance IDs are available.
            .chain(arena_components(room_tiles, cols, 4))
        {
            let cell = |index: usize| {
                [
                    (index % cols) * TILE_CELLS + 11,
                    (index / cols) * TILE_CELLS + 11,
                ]
            };
            if points.iter().any(|point| {
                point.kind == Kind::BossArena
                    && component
                        .binary_search(
                            &((point.position.y as usize / TILE_CELLS) * cols
                                + point.position.x as usize / TILE_CELLS),
                        )
                        .is_ok()
            }) {
                continue;
            }
            let midpoint: [usize; 2] = std::array::from_fn(|axis| {
                component
                    .iter()
                    .map(|&index| cell(index)[axis])
                    .sum::<usize>()
                    / component.len()
            });
            let Some((index, at)) = component
                .iter()
                .copied()
                .map(|index| (index, cell(index)))
                .filter(|&(_, [x, y])| {
                    grid.walkable
                        .get(y * grid.width + x)
                        .is_some_and(|&v| v != 0)
                })
                .min_by_key(|&(_, [x, y])| {
                    x.abs_diff(midpoint[0]).pow(2) + y.abs_diff(midpoint[1]).pow(2)
                })
            else {
                continue;
            };
            points.push(Point {
                id: index | TERRAIN_POINT_FLAG,
                position: grid.at(at),
                kind: Kind::BossArena,
                name: "Boss Arena".to_owned(),
                style: Kind::BossArena.style().to_owned(),
                sockets: None,
                motion: None,
            });
        }
        #[cfg(feature = "diagnostics")]
        if self.is_current(session.world) {
            let tile_paths: std::collections::BTreeSet<_> =
                paths.values().filter_map(Option::as_deref).collect();
            crate::bug_reports::terrain(serde_json::json!({
                "area": area_code, "instance": session.world.hash, "tiles": tiles.len(), "paths_read": paths.len(),
                "unique_tile_paths": tile_paths.len(),
                "tile_paths": tile_paths.into_iter().take(256).collect::<Vec<_>>(),
                "arenas": points.iter().filter(|point| point.kind == Kind::BossArena).count(),
                "candidates": arena_candidates.into_iter().map(|((path, x, y), (cell, rule, label))|
                    serde_json::json!({"path": path, "anchor": [x,y], "cell": cell, "rule": rule, "label": label}))
                    .collect::<Vec<_>>(),
            }));
        }
        points
    }

    fn entity_point(
        &self,
        id: u32,
        entity: usize,
        grid: &Grid,
        sleeping: bool,
        only_bosses: bool,
        encounters: Option<&crate::radar_encounters::Encounters>,
        tracked_render: Option<usize>,
        #[cfg(feature = "diagnostics")] scan: &mut crate::bug_reports::EntityScan,
    ) -> Option<Point> {
        let details = self.mem.pointer(entity + ENTITY_DETAILS)?;
        let path = self.mem.wstring(details + 8)?;
        let lower = path.to_ascii_lowercase();
        let known_boss = encounters.and_then(|catalog| catalog.boss(&lower));
        if only_bosses && known_boss.is_none() && !crate::poi::supplies_chest(&lower) {
            return None;
        }
        let currency_bell = lower == "metadata/terrain/gallows/act4/4_8b/objects/bellexalted";
        let first_skill_gem_chest =
            lower.split('@').next() == Some("metadata/chests/gallowstutorialchest1");
        let deshar_quest_corpse = lower == "metadata/chests/spirecorpsechest";
        let hushed_urn = lower == "metadata/terrain/gallows/act2/2_9/objects/trappedchest";
        let dryadic_ritual = lower.split('@').next()
            == Some("metadata/monsters/rootedguys/rootedguy04/raisedbranchmonsterlandmark");
        if !lower.starts_with("metadata/")
            || tracked_render.is_none() && lower.starts_with("metadata/characters/")
            || matches!(
                lower.split('@').next(),
                Some(
                    "metadata/monsters/pirates/objects/gunpowderlines"
                        | "metadata/monsters/pirates/campexplosion"
                        | "metadata/monsters/marakethsanctumtrial/hazards/groundspike"
                )
            )
        {
            return None;
        }
        let names = [
            "Render",
            "MinimapIcon",
            "ObjectMagicProperties",
            "Positioned",
            "Player",
            "NPC",
            "Chest",
            "Shrine",
            "Life",
            "Targetable",
            "StateMachine",
            "Animated",
            "Stats",
            "TriggerableBlockage",
        ];
        let Some(components) = self.components(entity, &names) else {
            #[cfg(feature = "diagnostics")]
            if known_boss.is_some() || boss_signal(&lower, "") {
                scan.candidate(
                    id,
                    &lower,
                    "",
                    sleeping,
                    None,
                    "components_unavailable",
                    None,
                );
            }
            return None;
        };
        let [
            Some(render),
            icon,
            rarity_component,
            positioned,
            player,
            npc,
            chest,
            shrine,
            life,
            targetable,
            state,
            animated,
            stats,
            blockage,
        ] = components
        else {
            #[cfg(feature = "diagnostics")]
            if known_boss.is_some() || boss_signal(&lower, "") {
                scan.candidate(id, &lower, "", sleeping, None, "no_render", None);
            }
            return None;
        };
        if player.is_some() || lower.starts_with("metadata/characters/") {
            if tracked_render.is_some_and(|local| local != render) && !sleeping {
                return Some(Point {
                    id: id as usize,
                    position: self.position(render).filter(|&p| grid.contains_entity(p))?,
                    kind: Kind::Other,
                    name: String::new(),
                    style: "coop".to_owned(),
                    sockets: None,
                    motion: Some((entity, render)),
                });
            }
            return None;
        }
        if !sleeping
            && lower.contains("door")
            && blockage.is_some_and(|addr| self.mem.array::<1>(addr + 0x30) == Some([0]))
        {
            let position = self
                .position(render)
                .filter(|&position| grid.contains_entity(position))?;
            return Some(Point {
                id: id as usize,
                position,
                kind: Kind::Other,
                name: String::new(),
                style: "open_door".to_owned(),
                sockets: None,
                motion: None,
            });
        }
        let rarity = rarity_component
            .and_then(|addr| self.mem.u32(addr + 0x144))
            .filter(|&rarity| rarity <= 3);
        let friendly = positioned
            .and_then(|addr| self.mem.array::<1>(addr + 0x1e0))
            .is_some_and(|[reaction]| reaction & 0x7f == 1);
        let icon_name = icon
            .and_then(|addr| self.mem.pointer(addr + 0x20))
            .and_then(|row| self.mem.pointer(row))
            .and_then(|name| self.mem.utf16(name, 96))
            .unwrap_or_default()
            .to_ascii_lowercase();
        let model = if lower.contains("expeditionmarker") {
            animated
                .and_then(|addr| self.model_path(addr))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let mod_names = if lower.contains("expedition") && !lower.contains("expeditionmarker") {
            rarity_component.map_or_else(Vec::new, |addr| self.mod_names(addr))
        } else {
            Vec::new()
        };
        if icon_name == "conquerorsencounterinactive"
            || chest.is_some_and(|addr| self.mem.array::<1>(addr + CHEST_OPENED) == Some([1]))
            || shrine.is_some_and(|addr| self.mem.array::<1>(addr + 0x24) == Some([1]))
        {
            let position = self.position(render)?;
            return Some(Point {
                id: id as usize,
                position,
                kind: Kind::Other,
                name: String::new(),
                style: "used".to_owned(),
                sockets: None,
                motion: None,
            });
        }
        let monster = lower.contains("/monsters/")
            && !lower.contains("/npc/")
            && npc.is_none()
            && positioned.is_some()
            && (life.is_some() || rarity.is_some());
        let boss =
            monster && !friendly && (known_boss.is_some() || boss_signal(&lower, &icon_name));
        #[cfg(feature = "diagnostics")]
        let candidate =
            known_boss.is_some() || boss_signal(&lower, &icon_name) || monster && rarity == Some(3);
        if only_bosses && !boss && !crate::poi::supplies_chest(&lower) {
            return None;
        }
        #[cfg(feature = "diagnostics")]
        let mut outcome = |reason, position: Option<Position>| {
            if candidate {
                scan.candidate(id, &lower, &icon_name, sleeping, rarity, reason, position);
            }
        };
        if sleeping && monster && !boss {
            #[cfg(feature = "diagnostics")]
            outcome("sleeping_non_boss", None);
            return None;
        }
        let stats = if monster {
            stats
                .and_then(|addr| self.mem.pointer(addr + 0x1c8))
                .and_then(|addr| self.mem.vector(addr + 0xf8, 8, 4096))
                .and_then(|(start, count)| {
                    let mut data = vec![0; count * 8];
                    self.mem.read(start, &mut data).then_some(data)
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let stat = |id: i32| {
            stats
                .as_chunks::<8>()
                .0
                .iter()
                .find(|entry| dword(*entry, 0) as i32 == id)
                .map(|entry| dword(entry, 4) as i32)
        };
        if monster
            && (lower.contains("daemon")
                || lower.contains("monster-mod")
                || stat(2423)
                    .map_or_else(|| life.is_some_and(|addr| self.dead(addr)), |dead| dead > 0))
        {
            #[cfg(feature = "diagnostics")]
            outcome("excluded_or_dead", None);
            return None;
        }
        let named = crate::poi::mechanic(&lower, &icon_name, &model, &mod_names);
        let mut special =
            named.filter(|(style, _)| !boss || known_boss.is_none() || *style == "delirium_boss");
        let kind = if lower.contains("waypoint") {
            Kind::Waypoint
        } else if lower.contains("checkpoint") {
            Kind::Checkpoint
        } else if lower.contains("quest")
            || lower.contains("rustobelisk")
            || lower.contains("obeliskofrust")
            || lower.contains("treeofsouls")
            || currency_bell
            || first_skill_gem_chest
            || deshar_quest_corpse
            || hushed_urn
            || dryadic_ritual
        {
            Kind::Quest
        } else if lower.contains("areatransition") || lower.contains("area_transition") {
            Kind::Exit
        } else if boss {
            if special.is_none()
                && targetable
                    .is_some_and(|addr| self.mem.array::<1>(addr + TARGETABLE_FLAG) == Some([0]))
                && (lower.contains("pinnacle") || icon_name.contains("pinnacle"))
            {
                special = Some(("pinnacle_inactive", "Pinnacle boss (inactive)"));
            }
            Kind::Boss
        } else if special.is_some() {
            if special.is_some_and(|(style, _)| style == "delirium_boss") {
                Kind::Boss
            } else {
                Kind::Other
            }
        } else if npc.is_some() || lower.contains("/npc/") {
            special = Some(if lower.contains("hooded") || lower.contains("quest") {
                ("special_npc", "")
            } else {
                ("npc", "")
            });
            Kind::Other
        } else if chest.is_some() {
            special = Some(if lower.contains("strongbox") {
                ("strongbox", "Strongbox")
            } else if lower.contains("breach") {
                ("breach_chest", "Breach Chest")
            } else if lower.contains("expedition") && lower.contains("leaguefaction") {
                ("expedition_logbook", "Logbook")
            } else if lower.contains("expedition") {
                ("expedition_chest", "Expedition Chest")
            } else if rarity == Some(2) {
                ("rare_chest", "Rare Chest")
            } else if rarity == Some(1) {
                ("magic_chest", "Magic Chest")
            } else {
                ("chest", "Chest")
            });
            Kind::Other
        } else if shrine.is_some() {
            special = Some(("shrine", "Shrine"));
            Kind::Other
        } else if monster {
            special = Some(if friendly {
                ("friendly", "")
            } else if stat(871) == Some(1) || icon_name.contains("hiddenmonster") {
                ("hidden_monster", "")
            } else {
                (
                    ["normal", "magic", "rare", "unique"][rarity.unwrap_or(0) as usize],
                    "",
                )
            });
            Kind::Other
        } else if icon.is_some() {
            Kind::Other
        } else {
            return None;
        };
        let Some(position) = self.position(render) else {
            #[cfg(feature = "diagnostics")]
            outcome("no_position", None);
            return None;
        };
        if !grid.contains_entity(position) {
            #[cfg(feature = "diagnostics")]
            outcome("outside_terrain", Some(position));
            return None;
        }
        #[cfg(feature = "diagnostics")]
        outcome(kind.style(), Some(position));
        let name = match kind {
            Kind::Boss => known_boss
                .map(str::to_owned)
                .unwrap_or_else(|| readable(path.rsplit('/').next().unwrap_or(&path))),
            Kind::Waypoint => "Waypoint".to_owned(),
            Kind::Checkpoint => "Checkpoint".to_owned(),
            Kind::Exit => "Area exit".to_owned(),
            Kind::Quest if currency_bell => "Bell - Currency".to_owned(),
            Kind::Quest if first_skill_gem_chest => "First Skill Gem".to_owned(),
            Kind::Quest if deshar_quest_corpse => "Quest Corpse (+2 Passive Points)".to_owned(),
            Kind::Quest if hushed_urn => "Shifting Vases (Hushed Urn)".to_owned(),
            Kind::Quest if dryadic_ritual => "Dryadic Ritual (Support gem)".to_owned(),
            Kind::Quest if lower == "metadata/chests/questchests/snakepit/snakeladypotionchest" => {
                "Corpse-snake Venom".to_owned()
            }
            Kind::Quest if lower.contains("treeofsoulsroots") => "Tree of Souls".to_owned(),
            _ => readable(path.rsplit('/').next()?),
        };
        let (style, name) = if let Some((style, label)) = special {
            (
                style.to_owned(),
                if label.is_empty() {
                    name
                } else {
                    label.to_owned()
                },
            )
        } else {
            (kind.style().to_owned(), name)
        };
        let sockets = (style == "runestone_encounter")
            .then(|| state.and_then(|addr| self.socket_count(addr, entity)))
            .flatten();
        Some(Point {
            id: id as usize,
            position,
            kind,
            name,
            style,
            sockets,
            motion: monster.then_some((entity, render)),
        })
    }

    fn dead(&self, life: usize) -> bool {
        self.mem
            .array::<8>(life + 0x1dc)
            .is_some_and(|v| dword(&v, 0) > 0 && dword(&v, 4) as i32 <= 0)
    }

    fn model_path(&self, animated: usize) -> Option<String> {
        let info = self.mem.pointer(animated + 0x358)?;
        let file = self.mem.pointer(info + 0x18)?;
        Some(self.mem.wstring(file + 8)?.to_ascii_lowercase())
    }

    fn mod_names(&self, component: usize) -> Vec<String> {
        [0x150, 0x168, 0x180, 0x198, 0x1b0]
            .into_iter()
            .filter_map(|offset| self.mem.vector(component + offset, 0x40, 256))
            .flat_map(|(base, count)| (0..count).map(move |i| base + i * 0x40 + 0x28))
            .filter_map(|slot| {
                self.mem
                    .pointer(slot)
                    .and_then(|row| self.mem.pointer(row))
                    .and_then(|name| self.mem.utf16(name, 96))
            })
            .map(|name| name.to_ascii_lowercase())
            .collect()
    }

    fn socket_count(&self, state: usize, entity: usize) -> Option<u32> {
        if let Some((first, count)) = self.mem.vector(state + 0x20, 8, 128) {
            for index in 0..count {
                let station = self
                    .mem
                    .pointer(first + index * 8)
                    .and_then(|node| self.mem.pointer(node))
                    .and_then(|sub| sub.checked_sub(0x98));
                if let Some(station) = station
                    && self.mem.pointer(station + 0x10) == Some(entity)
                    && let Some(count) = self.mem.u32(station + 0x38).filter(|n| *n <= 32)
                {
                    return Some(count);
                }
            }
        }
        let (values, count) = self.mem.vector(state + 0x160, 8, 256)?;
        let info = self.mem.pointer(state + 0x158)?;
        let names = self.mem.pointer(info + 0x10)?;
        (0..count).find_map(|index| {
            let name = self.mem.array::<32>(names + index * 0xc0)?;
            (name.starts_with(b"sockets\0") && word(&name, 16) == 7)
                .then(|| self.mem.u32(values + index * 8).filter(|n| *n <= 32))
                .flatten()
        })
    }

    fn components<const N: usize>(
        &self,
        entity: usize,
        names: &[&str; N],
    ) -> Option<[Option<usize>; N]> {
        let details = self.mem.pointer(entity + ENTITY_DETAILS)?;
        let lookup = self.mem.pointer(details + COMPONENT_LOOKUP)?;
        let (slots, count) = self.mem.vector(entity + ENTITY_COMPONENTS, 8, 128)?;
        let (entries, entry_count) = self.mem.vector(lookup + COMPONENT_NAMES, 16, 256)?;
        let mut records = vec![0; entry_count * 16];
        if !self.mem.read(entries, &mut records) {
            return None;
        }
        let mut result = [None; N];
        for record in records.as_chunks::<16>().0 {
            let i = dword(record, 8) as usize;
            if i >= count {
                continue;
            }
            let Some(name) = self.mem.array::<32>(word(record, 0)) else {
                continue;
            };
            let name = name.split(|&byte| byte == 0).next().unwrap_or_default();
            if let Some(target) = names
                .iter()
                .position(|expected| expected.as_bytes() == name)
            {
                let component = self.mem.pointer(slots + i * 8);
                result[target] =
                    component.filter(|&address| self.mem.pointer(address + 8) == Some(entity));
            }
        }
        Some(result)
    }
}

fn arena_components(
    mut tiles: std::collections::BTreeSet<usize>,
    cols: usize,
    gap: usize,
) -> Vec<Vec<usize>> {
    let mut groups = Vec::new();
    while let Some(first) = tiles.pop_first() {
        let mut group = vec![first];
        let mut cursor = 0;
        while let Some(&cell) = group.get(cursor) {
            cursor += 1;
            let col = cell % cols;
            let row = cell / cols;
            for y in row.saturating_sub(gap)..=row + gap {
                for x in col.saturating_sub(gap)..=(col + gap).min(cols - 1) {
                    if (gap > 1 || x == col || y == row) && tiles.remove(&(y * cols + x)) {
                        group.push(y * cols + x);
                    }
                }
            }
        }
        group.sort_unstable();
        groups.push(group);
    }
    groups
}

fn tile_anchor(tile: &[u8; TILE_STRIDE]) -> (u8, u8) {
    if tile[0x36] & 1 == 0 {
        (tile[0x34], tile[0x35])
    } else {
        (tile[0x35], tile[0x34])
    }
}

pub fn float(data: &[u8], offset: usize) -> f32 {
    f32::from_bits(dword(data, offset))
}

fn readable(name: &str) -> String {
    let mut text = String::new();
    let mut previous = ' ';
    for ch in name.chars().take(60) {
        if ch == '_' || ch == '-' {
            text.push(' ');
        } else {
            if previous.is_ascii_lowercase() && ch.is_ascii_uppercase() {
                text.push(' ');
            }
            text.push(ch);
        }
        previous = ch;
    }
    text
}

fn subtile_height(data: &[u8], index: usize) -> i8 {
    let (count, shift) = match data.len() {
        1 => return data[0] as i8,
        0x45 => (2, 1),
        0x89 => (4, 2),
        0x119 => (16, 4),
        _ => return data.get(index).copied().unwrap_or(0) as i8,
    };
    let per_byte = 8 / shift;
    let palette_index =
        (data[count + index / per_byte] >> (index % per_byte * shift)) & (count as u8 - 1);
    data[palette_index as usize] as i8
}

fn signature(image: &[u8], signature: &str, first: usize, second: usize) -> Option<(usize, usize)> {
    let pe = dword(image.get(0x3c..0x40)?, 0) as usize;
    let header = image.get(pe..pe.checked_add(24)?)?;
    if &header[..6] != b"PE\0\0\x64\x86" {
        return None;
    }
    let count = u16::from_le_bytes(header[6..8].try_into().ok()?) as usize;
    let table = pe + 24 + u16::from_le_bytes(header[20..22].try_into().ok()?) as usize;
    let pattern: Vec<_> = signature
        .split_whitespace()
        .map(|part| u8::from_str_radix(part, 16).ok())
        .collect();
    let mut found = None;
    let prefix: Vec<_> = pattern.iter().map_while(|&byte| byte).collect();
    for section in image
        .get(table..table.checked_add(count * 40)?)?
        .as_chunks::<40>()
        .0
    {
        if dword(section, 36) & 0x2000_0000 == 0 {
            continue;
        }
        let raw = dword(section, 20) as usize;
        let size = dword(section, 16) as usize;
        let virtual_address = dword(section, 12) as usize;
        for (offset, bytes) in image
            .get(raw..raw.checked_add(size)?)?
            .windows(pattern.len())
            .enumerate()
        {
            if !bytes.starts_with(&prefix)
                || !pattern
                    .iter()
                    .zip(bytes)
                    .all(|(expected, &byte)| expected.is_none_or(|value| value == byte))
            {
                continue;
            }
            let target_at = |operand: usize| {
                (virtual_address + offset + operand + 4)
                    .checked_add_signed(dword(bytes, operand) as i32 as isize)
            };
            let target = (target_at(first)?, target_at(second)?);
            if found.replace(target).is_some() {
                return None;
            }
        }
    }
    found
}

fn unpack_walkable(raw: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut cells = vec![0; width * height];
    for (row, packed) in cells
        .chunks_exact_mut(width)
        .zip(raw.chunks_exact(width.div_ceil(2)))
    {
        let (pairs, tail) = row.as_chunks_mut::<2>();
        for (pair, &byte) in pairs.iter_mut().zip(packed) {
            *pair = [byte & 15, byte >> 4];
        }
        if let [last] = tail {
            *last = packed[pairs.len()] & 15;
        }
    }
    cells
}

#[cfg(test)]
mod tests {
    #[test]
    fn walkable_rows_discard_padding_only_for_odd_widths() {
        assert_eq!(
            unpack_walkable(&[0x21, 0xf3, 0x54, 0xf6], 3, 2),
            [1, 2, 3, 4, 5, 6]
        );
        assert_eq!(unpack_walkable(&[0x21, 0xf3], 4, 1), [1, 2, 3, 15]);
    }

    #[test]
    fn sekhemas_foyer_loads_full_terrain_and_last_tile() {
        let game = Game::steam_layout_fixture();
        let mut area = vec![0_usize; (TERRAIN + BYTES_PER_ROW + 8) / 8];
        let session = Session {
            world: WorldSession {
                state: 0,
                area: area.as_ptr() as usize,
                hash: 0,
            },
            render: 0,
        };
        let terrain = &mut area[TERRAIN / 8..];
        let (cols, rows) = (305_usize, 281_usize);
        let stride = (cols * TILE_CELLS).div_ceil(2);
        terrain[TILES / 8..][..2].copy_from_slice(&[cols, rows]);
        terrain[BYTES_PER_ROW / 8] = stride;
        let mut tiles = vec![0_u8; cols * rows * TILE_STRIDE];
        *tiles.last_mut().unwrap() = 17;
        let mut raw = vec![0_u8; stride * rows * TILE_CELLS];
        *raw.last_mut().unwrap() = 0xfe;
        for (offset, bytes) in [(TILE_VECTOR, &tiles), (WALKABLE_VECTOR, &raw)] {
            let range = bytes.as_ptr_range();
            terrain[offset / 8..][..3].copy_from_slice(&[
                range.start as usize,
                range.end as usize,
                range.end as usize,
            ]);
        }
        std::hint::black_box((&area, &raw, &tiles));
        let loaded = game.tile_data(session).unwrap();
        assert_eq!(loaded.last(), Some(&17));
        let grid = game
            .terrain(session, loaded.as_chunks::<TILE_STRIDE>().0)
            .unwrap();
        assert_eq!((grid.width, grid.height), (7015, 6463));
        assert_eq!(grid.tile_heights.len(), cols * rows);
        assert_eq!(grid.walkable.last(), Some(&14));
        assert!(!grid.contains_entity(Position {
            x: 0.,
            y: 0.,
            z: -273.4375
        }));
    }
    #[test]
    fn moving_point_can_update_between_scans_and_rejects_reused_entities() {
        use super::*;

        let game = Game {
            mem: Memory::current_process(),
            slot: 0,

            rotation: None,
            #[cfg(feature = "diagnostics")]
            client: String::new(),
        };
        let mut entity = [0_u8; ENTITY_ID + 4];
        let mut render = [0_u8; RENDER_HEIGHT + 4];
        let grid = Grid {
            width: 100,
            height: 100,
            walkable: Vec::new(),
            tile_heights: Vec::new(),
            sub_heights: Vec::new(),
        };
        entity[ENTITY_ID..][..4].copy_from_slice(&17_u32.to_le_bytes());
        let mut point = Point {
            id: 17,
            position: Position {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            kind: Kind::Other,
            name: String::new(),
            style: "normal".into(),
            sockets: None,
            motion: Some((entity.as_ptr() as usize, render.as_ptr() as usize)),
        };
        for x in [14.0, 28.0] {
            render[RENDER_POSITION..][..4].copy_from_slice(&(x * GRID_TO_WORLD).to_le_bytes());
            std::hint::black_box(&render);
            assert!(game.refresh_position(&mut point, &grid));
            assert!((point.position.x - x).abs() < 0.001);
            assert!(!game.refresh_position(&mut point, &grid));
        }
        entity[ENTITY_ID..][..4].copy_from_slice(&18_u32.to_le_bytes());
        render[RENDER_POSITION..][..4].copy_from_slice(&(42.0 * GRID_TO_WORLD).to_le_bytes());
        std::hint::black_box((&entity, &render));
        assert!(!game.refresh_position(&mut point, &grid));
        assert!((point.position.x - 28.0).abs() < 0.001);
    }
    use super::*;
    use crate::settings::Settings;

    #[test]
    fn a_loading_screen_invalidates_cached_area_data_before_the_area_changes() {
        let mut area = [0_u8; AREA_HASH + 4];
        let hash = 17_u32;
        area[AREA_HASH..].copy_from_slice(&hash.to_le_bytes());
        let mut state = [0_usize; IN_GAME_AREA / 8 + 1];
        state[IN_GAME_AREA / 8] = area.as_ptr() as usize;
        let mut visible = [state.as_ptr() as usize];
        let escape = [0_usize];
        let loading = [0_usize];
        let mut root = [0_usize; IN_GAME_SLOT / 8 + 1];
        root[IN_GAME_SLOT / 8] = state.as_ptr() as usize;
        root[ESCAPE_STATE_SLOT / 8] = escape.as_ptr() as usize;
        root[STATE_VECTOR / 8..][..3].copy_from_slice(&[
            visible.as_ptr() as usize,
            visible.as_ptr() as usize + 8,
            visible.as_ptr() as usize + 8,
        ]);
        let slot = root.as_ptr() as usize;
        let game = Game {
            mem: Memory::current_process(),
            slot: &slot as *const usize as usize,

            rotation: None,
            #[cfg(feature = "diagnostics")]
            client: String::new(),
        };
        let session = Session {
            world: WorldSession {
                state: state.as_ptr() as usize,
                area: area.as_ptr() as usize,
                hash,
            },
            render: 0,
        };
        std::hint::black_box((&slot, &root, &state, &area));
        for (active, expected) in [
            (session.world.state, true),
            (loading.as_ptr() as usize, false),
            (escape.as_ptr() as usize, true),
        ] {
            visible[0] = active;
            std::hint::black_box(&visible);
            assert_eq!(game.is_current(session.world), expected);
            assert_eq!(game.world(), expected.then_some(session.world));
            assert!(
                game.session().is_none(),
                "a valid world need not have a player"
            );
        }
    }

    #[test]
    fn a_hidden_map_container_overrides_a_cached_view() {
        use crate::{map_ui::View, settings::Settings};

        let mut maps = [0_usize; UI_FLAGS / 8 + 1];
        maps[1] = maps.as_ptr() as usize;
        let mut large = [0_usize; 0x400 / 8];
        for (i, v) in [0.5f32, -0.5, 0.5, 0., -0.5, -0.5, 0.5]
            .into_iter()
            .enumerate()
        {
            large[0x3c8 / 8 + i / 2] |= (v.to_bits() as usize) << ((i % 2) * 32);
        }
        let mut small = [0_usize; UI_FLAGS / 8 + 1];
        large[1] = large.as_ptr() as usize;
        small[1] = small.as_ptr() as usize;
        let map_children = [large.as_ptr() as usize, small.as_ptr() as usize];
        maps[UI_CHILDREN / 8..UI_CHILDREN / 8 + 3].copy_from_slice(&[
            map_children.as_ptr() as usize,
            map_children.as_ptr_range().end as usize,
            map_children.as_ptr_range().end as usize,
        ]);
        let mut passive_panel = [0_usize; UI_FLAGS / 8 + 1];
        passive_panel[1] = passive_panel.as_ptr() as usize;
        let mut adjacent_panel = [0_usize; UI_FLAGS / 8 + 1];
        adjacent_panel[1] = adjacent_panel.as_ptr() as usize;
        adjacent_panel[UI_FLAGS / 8] = 0x5626f5;
        let mut children = [0_usize; 27];
        children[MAP_VIEWPORTS] = maps.as_ptr() as usize;
        children[25] = passive_panel.as_ptr() as usize;
        children[24] = adjacent_panel.as_ptr() as usize;
        let mut ui = [0_usize; UI_CHILDREN / 8 + 3];
        ui[UI_CHILDREN / 8..].copy_from_slice(&[
            children.as_ptr() as usize,
            children.as_ptr_range().end as usize,
            children.as_ptr_range().end as usize,
        ]);
        let mut state = [0_usize; IN_GAME_CONTROLLER_UI / 8 + 1];
        state[IN_GAME_UI / 8] = ui.as_ptr() as usize;
        let game = Game {
            mem: Memory::current_process(),
            slot: 0,

            rotation: None,
            #[cfg(feature = "diagnostics")]
            client: String::new(),
        };
        let session = Session {
            world: WorldSession {
                state: state.as_ptr() as usize,
                area: 0,
                hash: 0,
            },
            render: 0,
        };
        let cached = Some(View {
            clip: [0, 0, 1920, 1080],
            center: [960.0, 540.0],
            scale: 1.0,
            large: true,
            icon_scale: 1.0,
        });
        let settings = Settings::default();
        std::hint::black_box((&state, &ui, &children));
        large[UI_FLAGS / 8] = 0x800;
        for (container, large_flags, expected) in [
            (0x800, 0x800, cached),
            (0, 0x800, None),
            (0x800, 0, None),
            (0x800, 0x800, cached),
        ] {
            maps[UI_FLAGS / 8] = container;
            large[UI_FLAGS / 8] = large_flags;
            std::hint::black_box((&maps, &large, &small, &map_children));
            assert_eq!(
                game.map_view(session, 1920, 1080, &settings, cached),
                expected
            );
        }
        for (flags, expected) in [(0x5626f5, false), (0x562ef5, true), (0x5626f5, false)] {
            passive_panel[UI_FLAGS / 8] = flags;
            std::hint::black_box((&passive_panel, &adjacent_panel));
            assert_eq!(game.passive_tree_visible(session.world), expected);
        }
    }

    #[test]
    fn poe2_1_0_hides_the_overlay_for_either_passive_tree_view() {
        let mut panels = [[0_usize; UI_FLAGS / 8 + 1]; 3];
        for panel in &mut panels {
            panel[1] = panel.as_ptr() as usize;
        }
        let mut children = [0_usize; 27];
        children[23] = panels[0].as_ptr() as usize;
        children[25] = panels[1].as_ptr() as usize;
        children[26] = panels[2].as_ptr() as usize;
        let mut ui = [0_usize; UI_CHILDREN / 8 + 3];
        let range = children.as_ptr_range();
        ui[UI_CHILDREN / 8..].copy_from_slice(&[
            range.start as usize,
            range.end as usize,
            range.end as usize,
        ]);
        let game = Game {
            mem: Memory::current_process(),
            slot: 0,

            rotation: None,
            #[cfg(feature = "diagnostics")]
            client: String::new(),
        };
        let mut state = [0_usize; IN_GAME_CONTROLLER_UI / 8 + 1];
        state[IN_GAME_UI / 8] = ui.as_ptr() as usize;
        let session = Session {
            world: WorldSession {
                state: state.as_ptr() as usize,
                area: 0,
                hash: 0,
            },
            render: 0,
        };
        std::hint::black_box((&state, &ui, &children));

        for (visible_panel, expected) in [(0, false), (1, true), (2, true), (0, false)] {
            for (index, panel) in panels.iter_mut().enumerate() {
                panel[UI_FLAGS / 8] = if index == visible_panel { 0x800 } else { 0 };
            }
            std::hint::black_box(&panels);
            assert_eq!(game.passive_tree_visible(session.world), expected);
        }
    }

    #[test]
    fn radar_projects_the_controller_large_map_and_minimap() {
        let mut game_ui = [0_usize; UI_CHILDREN / 8 + 3];
        let mut maps = [0_usize; UI_FLAGS / 8 + 1];
        let mut large = [0_usize; MAP_ZOOM / 8 + 1];
        let mut small = large;
        for widget in [&mut large, &mut small] {
            widget[1] = widget.as_ptr() as usize;
            widget[MAP_ZOOM / 8] = 0.5_f32.to_bits() as usize;
            widget[UI_MULTIPLIER / 8] = 1_f32.to_bits() as usize;
        }
        small[UI_SIZE / 8] = 320_f32.to_bits() as usize | ((240_f32.to_bits() as usize) << 32);
        let views = [0, large.as_ptr() as usize, small.as_ptr() as usize];
        let set_children = |widget: &mut [usize], children: &[usize]| {
            let range = children.as_ptr_range();
            widget[UI_CHILDREN / 8..][..3].copy_from_slice(&[
                range.start as usize,
                range.end as usize,
                range.end as usize,
            ]);
        };
        maps[1] = maps.as_ptr() as usize;
        maps[UI_FLAGS / 8] = 0x502ef5;
        set_children(&mut maps, &views);
        let mut other = [0_usize; UI_FLAGS / 8 + 1];
        other[1] = other.as_ptr() as usize;
        other[UI_FLAGS / 8] = 0x502ef1;
        let map_address = maps.as_ptr() as usize;
        let other_address = other.as_ptr() as usize;
        let root_layouts = [[map_address, 0, 0], [other_address, 0, map_address]];
        let mut state = [0_usize; IN_GAME_CONTROLLER_UI / 8 + 1];
        state[IN_GAME_CONTROLLER_UI / 8] = game_ui.as_ptr() as usize;
        let game = Game {
            mem: Memory::current_process(),
            slot: 0,

            rotation: None,
            #[cfg(feature = "diagnostics")]
            client: String::new(),
        };
        let session = Session {
            world: WorldSession {
                state: state.as_ptr() as usize,
                area: 0,
                hash: 0,
            },
            render: 0,
        };
        let settings = Settings::default();
        let desktop = [0_usize; UI_CHILDREN / 8 + 3];
        state[IN_GAME_UI / 8] = desktop.as_ptr() as usize;
        for (root_children, show_large) in root_layouts
            .iter()
            .flat_map(|children| [true, false].map(|large| (children, large)))
        {
            set_children(&mut game_ui, root_children);
            large[UI_FLAGS / 8] = if show_large { 0x800 } else { 0 };
            small[UI_FLAGS / 8] = if show_large { 0 } else { 0x800 };
            std::hint::black_box((
                &game_ui,
                &maps,
                &large,
                &small,
                &other,
                &views,
                &root_children,
                &state,
            ));
            std::hint::black_box(&desktop);
            assert!(game.map_layout(session).unwrap().2);
            let view = game.map_view(session, 2560, 1440, &settings, None).unwrap();
            assert_eq!(view.large, show_large);
            assert_eq!(
                view.clip,
                if show_large {
                    [0, 0, 2560, 1440]
                } else {
                    [0, 0, 320, 240]
                }
            );
        }

        // The first HUD keeps its minimap visible while a second opens the large map.
        let mini_views = [0, 0, small.as_ptr() as usize];
        let full_views = [0, large.as_ptr() as usize, 0];
        let split = [map_address, 0, other_address];
        set_children(&mut game_ui, &split);
        set_children(&mut maps, &mini_views);
        set_children(&mut other, &full_views);
        other[UI_FLAGS / 8] = 0x502ef5;
        small[UI_FLAGS / 8] = 0x800;
        let mut previous = None;
        for open in [false, true, false] {
            large[UI_FLAGS / 8] = if open { 0x800 } else { 0 };
            std::hint::black_box((
                &game_ui,
                &split,
                &maps,
                &other,
                &mini_views,
                &full_views,
                &large,
                &small,
            ));
            let view = game
                .map_view(session, 2560, 1440, &settings, previous)
                .unwrap();
            assert_eq!(view.large, open);
            assert_eq!(view.clip[2], if open { 2560 } else { 320 });
            previous = Some(view);
        }
    }

    #[test]
    fn poe2_1_0_maps_use_live_pan_and_zoom_with_calibrated_scales() {
        let mut large = [0_usize; 0x3e8 / 8];
        large[1] = large.as_ptr() as usize;
        large[UI_FLAGS / 8] = 0x800;
        large[UI_MULTIPLIER / 8] = 1_f32.to_bits() as usize;
        large[MAP_ZOOM / 8] = 1_f32.to_bits() as usize;
        let basis = [
            0.0005524272_f32,
            -0.0007856745,
            0.00042468848,
            0.0,
            -0.0005524272,
            -0.0007856745,
            0.00042468848,
            0.0,
        ];
        for (word, pair) in large[0x3c8 / 8..].iter_mut().zip(basis.chunks_exact(2)) {
            *word = pair[0].to_bits() as usize | ((pair[1].to_bits() as usize) << 32);
        }

        let mut small = [0_usize; MAP_ZOOM / 8 + 1];
        small[1] = small.as_ptr() as usize;
        small[UI_MULTIPLIER / 8] = 1_f32.to_bits() as usize;
        small[UI_POSITION / 8] = 2190_f32.to_bits() as usize | ((9_f32.to_bits() as usize) << 32);
        small[UI_SIZE / 8] = 362_f32.to_bits() as usize | ((362_f32.to_bits() as usize) << 32);
        small[MAP_ZOOM / 8] = 1_f32.to_bits() as usize;

        let map_children = [large.as_ptr() as usize, small.as_ptr() as usize];
        let mut maps = [0_usize; UI_FLAGS / 8 + 1];
        let mut ui = [0_usize; UI_CHILDREN / 8 + 3];
        let set_children = |element: &mut [usize], children: &[usize]| {
            let range = children.as_ptr_range();
            element[1] = element.as_ptr() as usize;
            element[UI_CHILDREN / 8..][..3].copy_from_slice(&[
                range.start as usize,
                range.end as usize,
                range.end as usize,
            ]);
        };
        maps[UI_FLAGS / 8] = 0x800;
        set_children(&mut maps, &map_children);
        let mut ui_children = [0_usize; MAP_VIEWPORTS + 1];
        ui_children[MAP_VIEWPORTS] = maps.as_ptr() as usize;
        set_children(&mut ui, &ui_children);

        let game = Game {
            mem: Memory::current_process(),
            slot: 0,

            rotation: None,
            #[cfg(feature = "diagnostics")]
            client: String::new(),
        };
        let mut state = [0_usize; IN_GAME_CONTROLLER_UI / 8 + 1];
        state[IN_GAME_UI / 8] = ui.as_ptr() as usize;
        let session = Session {
            world: WorldSession {
                state: state.as_ptr() as usize,
                area: 0,
                hash: 0,
            },
            render: 0,
        };
        let settings = Settings::default();
        let project = || game.map_view(session, 2560, 1440, &settings, None).unwrap();
        std::hint::black_box((
            &state,
            &ui,
            &ui_children,
            &maps,
            &map_children,
            &large,
            &small,
        ));
        let baseline = project();
        assert!(baseline.large);
        assert!((baseline.scale - 1.056606).abs() < 0.00001);

        large[MAP_SHIFT / 8] = 48_f32.to_bits() as usize | ((-32_f32).to_bits() as usize) << 32;
        large[MAP_ZOOM / 8] = 1.5_f32.to_bits() as usize;
        std::hint::black_box(&large);
        let moved = project();
        assert_eq!(moved.center, [48.0, -32.0]);
        assert!((moved.scale / baseline.scale - 1.5).abs() < 0.00001);

        large[UI_FLAGS / 8] = 0;
        small[UI_FLAGS / 8] = 0x800;
        std::hint::black_box((&large, &small));
        let minimap = project();
        assert!(!minimap.large);
        assert_eq!(minimap.clip, [2190, 9, 2552, 371]);
        assert_eq!(minimap.center, [2371.0, 190.0]);
        assert!((minimap.scale - 1.064373).abs() < 0.00001);

        small[MAP_ZOOM / 8] = 1.5_f32.to_bits() as usize;
        std::hint::black_box(&small);
        assert!((project().scale / minimap.scale - 1.5).abs() < 0.00001);

        ui_children.swap(MAP_VIEWPORTS, MAP_VIEWPORTS - 1);
        std::hint::black_box(&ui_children);
        assert_eq!(project().center, minimap.center);
    }

    #[test]
    fn atlas_panel_follows_the_controller_world_path() {
        use crate::atlas_revealer::{Panel, PanelState};

        type Element = [usize; UI_FLAGS / 8 + 1];
        fn link(element: &mut Element, index: usize, child: usize, children: &mut [usize]) {
            children[index] = child;
            let range = children.as_ptr_range();
            let address = element.as_ptr() as usize;
            element[1] = address;
            element[UI_CHILDREN / 8..][..3].copy_from_slice(&[
                range.start as usize,
                range.end as usize,
                range.end as usize,
            ]);
        }

        let mut atlas: Element = [0; UI_FLAGS / 8 + 1];
        atlas[UI_FLAGS / 8] = 0x800;
        let mut map = atlas;
        let mut world = atlas;
        let mut atlas_tab = atlas;
        let mut tabs = atlas;
        let mut menu = atlas;
        let mut controller = atlas;
        let desktop = atlas;
        let mut atlas_children = [0; 1];
        let mut map_children = [0; 7];
        let mut world_children = [0; 1];
        let mut atlas_tab_children = [0; 1];
        let mut tabs_children = [0; 4];
        let mut menu_children = [0; 3];
        let mut controller_children = [0; 18];
        link(&mut atlas, 0, 0, &mut atlas_children);
        link(&mut map, 6, atlas.as_ptr() as usize, &mut map_children);
        link(&mut world, 0, map.as_ptr() as usize, &mut world_children);
        link(
            &mut atlas_tab,
            0,
            world.as_ptr() as usize,
            &mut atlas_tab_children,
        );
        link(
            &mut tabs,
            3,
            atlas_tab.as_ptr() as usize,
            &mut tabs_children,
        );
        link(&mut menu, 2, tabs.as_ptr() as usize, &mut menu_children);
        link(
            &mut controller,
            17,
            menu.as_ptr() as usize,
            &mut controller_children,
        );
        let mut state = [0; IN_GAME_CONTROLLER_UI / 8 + 1];
        state[IN_GAME_UI / 8] = desktop.as_ptr() as usize;
        state[IN_GAME_CONTROLLER_UI / 8] = controller.as_ptr() as usize;
        let game = Game {
            mem: Memory::current_process(),
            slot: 0,

            rotation: None,
            #[cfg(feature = "diagnostics")]
            client: String::new(),
        };
        let session = Session {
            world: WorldSession {
                state: state.as_ptr() as usize,
                area: 0,
                hash: 0,
            },
            render: 0,
        };
        std::hint::black_box((
            &atlas,
            &map,
            &world,
            &atlas_tab,
            &tabs,
            &menu,
            &controller,
            &desktop,
            &state,
        ));
        for _ in 0..2 {
            std::hint::black_box((
                &atlas_children,
                &map_children,
                &world_children,
                &atlas_tab_children,
                &tabs_children,
                &menu_children,
                &controller_children,
            ));
            let panel = Panel::find(&game, session.world).unwrap();
            assert_eq!(panel.address, atlas.as_ptr() as usize);
            assert_eq!(panel.world_ui, world.as_ptr() as usize);
            controller_children.swap(16, 17);
        }
        atlas[UI_CHILDREN / 8 + 1] = atlas[UI_CHILDREN / 8];
        std::hint::black_box(&atlas);
        assert_eq!(Panel::observe(&game, session.world), PanelState::Loading);
        atlas[UI_FLAGS / 8] = 0;
        std::hint::black_box(&atlas);
        assert_eq!(Panel::observe(&game, session.world), PanelState::Closed);
        controller_children.fill(0);
        std::hint::black_box(&controller_children);
        assert_eq!(
            Panel::observe(&game, session.world),
            PanelState::Unavailable
        );
    }

    #[test]
    fn hub_filter_uses_town_flag_and_does_not_hide_maps() {
        assert!(is_hub("G1_town", true));
        assert!(is_hub("HideoutForest", false));
        assert!(!is_hub("MapHideoutForest", false));
        assert!(!is_hub("G1_4", false));
    }

    #[test]
    fn compressed_elevations_preserve_signed_palette_values() {
        let mut values = [0; 0x45];
        values[0] = 246;
        values[1] = 12;
        values[2] = 0b0000_0010;
        assert_eq!(subtile_height(&values, 0), -10);
        assert_eq!(subtile_height(&values, 1), 12);
        assert_eq!(subtile_height(&values, 528), -10);
    }

    #[test]
    fn boss_signal_uses_path_and_icon_and_excludes_leashed_monster() {
        assert!(super::boss_signal(
            "metadata/monsters/pinnacle/arbiter@82",
            ""
        ));
        assert!(super::boss_signal(
            "metadata/monsters/arbiter@82",
            "mapboss"
        ));
        assert!(!super::boss_signal("metadata/monsters/unique", ""));
        assert!(!super::boss_signal(
            "metadata/monsters/skeletonsoldier/rusted/rustedsoldieronehandswordboss@5",
            ""
        ));
        assert!(super::boss_signal(
            "metadata/monsters/rustking/therustkingboss@5",
            ""
        ));
        assert!(!super::boss_signal(
            "metadata/monsters/chawmongrel/chawmongrelleashboss@82",
            "mapboss"
        ));
    }

    #[test]
    fn arena_cells_group_by_world_adjacency_without_wrapping_rows() {
        let groups = super::arena_components([3, 4, 5, 9, 15].into_iter().collect(), 4, 1);
        assert_eq!(groups, vec![vec![3], vec![4, 5, 9], vec![15]]);
        let rooms = super::arena_components([0, 4, 88, 192].into_iter().collect(), 21, 4);
        assert_eq!(rooms, vec![vec![0, 4, 88], vec![192]]);
    }
}
