//! Game attachment, world identity and player telemetry. Terrain, landmarks
//! and entity tables have separate readers and tests under game/.
mod entities;
mod landmarks;
mod terrain;
#[cfg(test)]
mod tests;

pub use entities::Observations;
#[cfg(feature = "diagnostics")]
use sha2::{Digest, Sha256};
pub use terrain::Grid;

use crate::{
    memory::{Memory, dword, word},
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

pub const HIVEBLOOD_CAP: u32 = 100_000;

pub struct Resources {
    pub character: String,
    pub hiveblood: Option<u32>,
    pub gold: Option<u32>,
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

    pub fn player_session(&self, world: WorldSession) -> Option<Session> {
        let player = self.mem.pointer(world.area + LOCAL_PLAYER)?;
        let components = self.components(player, &["Render", "Player"])?;
        let [Some(render), Some(_)] = components else {
            return None;
        };
        self.position(render)?;
        Some(Session { world, render })
    }

    pub fn resources(&self, world: WorldSession) -> Option<Resources> {
        let entity = self.mem.pointer(world.area + LOCAL_PLAYER)?;
        let [player] = self.components(entity, &["Player"])?;
        let player = player?;
        let character = self.mem.wstring(player + PLAYER_NAME)?;
        let data = self.mem.pointer(player + PLAYER_SERVER_DATA)?;
        let resources = self.mem.pointer(data + PLAYER_RESOURCES)?;
        let gold = self
            .mem
            .u32(resources + RESOURCE_GOLD)
            .filter(|&n| n != u32::MAX);
        let hiveblood = self.hiveblood(world, resources);
        self.is_current(world).then_some(Resources {
            character,
            hiveblood,
            gold,
        })
    }

    fn hiveblood(&self, world: WorldSession, resources: usize) -> Option<u32> {
        let value = self.mem.u32(resources + RESOURCE_HIVEBLOOD)?;
        match value {
            // A new area starts at zero even when the character has a balance.
            0 if self.area(world)?.code != "ChayulaLeague" => None,
            0..=HIVEBLOOD_CAP => Some(value),
            _ => None,
        }
    }

    pub fn is_current(&self, session: WorldSession) -> bool {
        self.active_game_state() == Some(session.state)
            && self.mem.pointer(session.state + IN_GAME_AREA) == Some(session.area)
            && self.area_hash(session.area) == Some(session.hash)
    }

    fn area_hash(&self, area: usize) -> Option<u32> {
        self.mem.u32(area + AREA_HASH)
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
