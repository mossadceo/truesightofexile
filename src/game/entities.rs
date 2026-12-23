//! Dynamic entity tables and component reads. Scan settings are fixed for
//! an entire table, including the optional co-op player and sleeping entries.
#[cfg(any(test, feature = "diagnostics"))]
use super::Position;
use super::{Game, Grid, Kind, Point, ScanOptions, Session, readable};
use crate::{
    memory::{dword, pointer, word},
    offsets::*,
};
use std::collections::HashSet;

fn boss_signal(path: &str, icon: &str) -> bool {
    let path = path.split('@').next().unwrap_or(path).trim_end();
    !matches!(
        path,
        "metadata/monsters/chawmongrel/chawmongrelleashboss"
            | "metadata/monsters/skeletonsoldier/rusted/rustedsoldieronehandswordboss"
            | "metadata/monsters/skeletonsoldier/rusted/rustedsoldieronehandswordshieldboss_"
    ) && (path.contains("boss") || path.contains("/pinnacle/") || icon.contains("boss"))
}

#[derive(Clone, Copy)]
struct Table<'a> {
    grid: &'a Grid,
    encounters: Option<&'a crate::radar_encounters::Encounters>,
    tracked_render: Option<usize>,
    sleeping: bool,
    only_bosses: bool,
}

impl Game {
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
            let table = Table {
                grid,
                encounters,
                tracked_render: coop.then_some(session.render),
                sleeping: map != 0,
                only_bosses,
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
                    &table,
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

    fn entity_point(
        &self,
        id: u32,
        entity: usize,
        table: &Table<'_>,
        #[cfg(feature = "diagnostics")] scan: &mut crate::bug_reports::EntityScan,
    ) -> Option<Point> {
        let Table {
            grid,
            encounters,
            tracked_render,
            sleeping,
            only_bosses,
        } = *table;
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::Memory;
    #[test]
    fn moving_point_can_update_between_scans_and_rejects_reused_entities() {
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
}
