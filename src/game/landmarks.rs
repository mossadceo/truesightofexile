//! Static points from tile paths, anchor tables and connected arena cells.
#[cfg(feature = "diagnostics")]
use super::Session;
use super::{Game, Grid, Kind, Point, TERRAIN_POINT_FLAG, readable};
use crate::{
    memory::{pointer, word},
    offsets::{TILE_CELLS, TILE_FILE_DETAILS, TILE_STRIDE},
};
use std::collections::{HashMap, HashSet};
mod catalog;
use catalog::{Asset, stem};

impl Game {
    pub fn landmarks(
        &self,
        grid: &Grid,
        area_code: &str,
        tiles: &[[u8; TILE_STRIDE]],
        #[cfg(feature = "diagnostics")] session: Session,
    ) -> Vec<Point> {
        let cols = grid.width / TILE_CELLS;
        let mut paths = HashMap::new();
        let mut points = Vec::new();
        let encounters = crate::radar_encounters::for_area(area_code);
        let mut arena_tiles = std::collections::BTreeSet::new();
        let mut room_tiles = std::collections::BTreeSet::new();
        let mut blanks = HashSet::new();
        #[cfg(feature = "diagnostics")]
        let mut arena_candidates = std::collections::BTreeMap::new();
        for (index, tile) in tiles.iter().enumerate() {
            let file = word(tile, 8);
            if !pointer(file) {
                continue;
            }
            let (asset, forced_blank) = paths.entry(file).or_insert_with(|| {
                let asset = self
                    .mem
                    .wstring(file + 8)
                    .map(|path| Asset::new(path, area_code, encounters));
                // Tile sets can give the same fill tag completely different filenames.
                let forced_blank = area_code.starts_with("Map")
                    && self
                        .mem
                        .pointer(file + TILE_FILE_DETAILS)
                        .and_then(|details| self.mem.wstring(details))
                        .is_some_and(|tag| tag == "forcedblank");
                (asset, forced_blank)
            });
            if *forced_blank {
                blanks.insert((index % cols, index / cols));
            }
            let Some(asset) = asset.as_ref() else {
                continue;
            };
            let lower = &asset.lower;
            let (tile_x, tile_y) = tile_anchor(tile);
            let cell = [
                (index % cols) * TILE_CELLS + 11,
                (index / cols) * TILE_CELLS + 11,
            ];
            let key = stem(lower);
            let has = |words: &[&str]| words.iter().any(|word| key.contains(word));
            let arena = asset.style([tile_x, tile_y]);
            let landmark = asset.label([tile_x, tile_y]);
            let label = landmark.map(|(label, _)| label);
            let indexed_arena = asset.arena;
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
            if asset.room {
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
            } else if let Some((label, is_exit)) = landmark {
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
                && !asset.has_labels()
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
                (Kind::BossArena, readable(stem(&asset.path)))
            } else if tile_x == 0 && tile_y == 0 && has(&["quest", "obeliskofrust", "rustobelisk"])
            {
                (Kind::Quest, readable(stem(&asset.path)))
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
        for &(x, y) in &blanks {
            if !breach_slot(&blanks, x, y, area_code) {
                continue;
            }
            let cell = [x, y].map(|tile| tile * TILE_CELLS + TILE_CELLS / 2);
            if grid.walkable[cell[1] * grid.width + cell[0]] == 0 {
                continue;
            }
            points.push(Point {
                id: (y * cols + x) | TERRAIN_POINT_FLAG,
                position: grid.cell_center(cell),
                kind: Kind::Landmark,
                name: "Breach?".into(),
                style: "breach".into(),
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
            let tile_paths: std::collections::BTreeSet<_> = paths
                .values()
                .filter_map(|(asset, _)| asset.as_ref())
                .map(|asset| asset.path.as_str())
                .collect();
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
}

// BrequelPortal.arm reserves a 3x3 forced blank and places the initiator at (34, 34).
fn breach_slot(blanks: &HashSet<(usize, usize)>, x: usize, y: usize, area: &str) -> bool {
    let filled = |x: usize, y: usize| {
        (y - 1..=y + 1).all(|j| (x - 1..=x + 1).all(|i| blanks.contains(&(i, j))))
    };
    if x == 0 || y == 0 || !filled(x, y) {
        return false;
    }
    if area == "MapSunTemple" {
        // Each 6x6 mission room has forced corners and exactly one central slot.
        let (left, top) = (x / 6 * 6, y / 6 * 6);
        if !matches!(x % 6, 2 | 3) || !matches!(y % 6, 2 | 3) {
            return false;
        }
        let corners = [left, left + 5]
            .into_iter()
            .all(|i| [top, top + 5].into_iter().all(|j| blanks.contains(&(i, j))));
        return corners
            && (left + 2..=left + 3)
                .all(|i| (top + 2..=top + 3).all(|j| (i, j) == (x, y) || !filled(i, j)));
    }
    // Elsewhere, reject windows cut from larger patches of reserved floor.
    !(x - 1..=x + 1).any(|i| y >= 2 && blanks.contains(&(i, y - 2)) || blanks.contains(&(i, y + 2)))
        && !(y - 1..=y + 1)
            .any(|j| x >= 2 && blanks.contains(&(x - 2, j)) || blanks.contains(&(x + 2, j)))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sun_temple_breach_slots_can_touch_other_forced_tiles_but_must_be_open() {
        // Two room layouts from Sun Temple, then a supplies room and a corner.
        let rows = [
            "##..####..####..##.##...",
            "....###########.##..###.",
            ".####..####..####...###.",
            "..###...###...###...####",
            "#.#######.########......",
            "##..####..####..##.##..#",
        ];
        let width = rows[0].len() * TILE_CELLS;
        let height = rows.len() * TILE_CELLS;
        let mut grid = Grid {
            width,
            height,
            walkable: vec![5; width * height],
            tile_heights: vec![],
            sub_heights: vec![],
        };
        grid.walkable[(3 * TILE_CELLS + 11) * width + 15 * TILE_CELLS + 11] = 0;
        let path: Vec<u16> = "Metadata/Terrain/unique_floor.tdt".encode_utf16().collect();
        let tag: Vec<u16> = "forcedblank".encode_utf16().collect();
        let details = [tag.as_ptr() as usize, 0, tag.len(), tag.len()];
        let file = [
            0,
            path.as_ptr() as usize,
            0,
            path.len(),
            path.len(),
            details.as_ptr() as usize,
        ];
        let tiles: Vec<_> = rows
            .iter()
            .flat_map(|row| row.bytes())
            .map(|cell| {
                let mut tile = [0; TILE_STRIDE];
                if cell == b'#' {
                    tile[8..16].copy_from_slice(&(file.as_ptr() as usize).to_le_bytes());
                }
                tile
            })
            .collect();
        std::hint::black_box((&file, &path, &details, &tag));
        let points = Game::steam_layout_fixture().landmarks(
            &grid,
            "MapSunTemple",
            &tiles,
            #[cfg(feature = "diagnostics")]
            Session {
                world: crate::game::WorldSession {
                    state: 0,
                    area: 0,
                    hash: 0,
                },
                render: 0,
            },
        );
        let mut centers: Vec<_> = points
            .iter()
            .filter(|p| p.style == "breach")
            .map(|p| (p.position.x, p.position.y))
            .collect();
        centers.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(centers, [(80.5, 80.5), (218.5, 57.5)]);
    }

    #[test]
    fn other_maps_require_an_isolated_complete_breach_footprint() {
        let mut patch: HashSet<_> = (0..3).flat_map(|x| (0..3).map(move |y| (x, y))).collect();
        assert!(breach_slot(&patch, 1, 1, "MapMire"));
        assert!(!breach_slot(&patch, 0, 0, "MapMire"));
        patch.insert((3, 0));
        assert!(!breach_slot(&patch, 1, 1, "MapMire"));
        patch.remove(&(3, 0));
        patch.remove(&(2, 2));
        assert!(!breach_slot(&patch, 1, 1, "MapMire"));
    }

    #[test]
    fn a_single_sun_temple_room_cannot_supply_four_overlapping_breach_sites() {
        let room: HashSet<_> = (0..6).flat_map(|x| (0..6).map(move |y| (x, y))).collect();
        assert!(
            !room
                .iter()
                .any(|&(x, y)| breach_slot(&room, x, y, "MapSunTemple"))
        );
    }

    #[test]
    fn arena_cells_group_by_world_adjacency_without_wrapping_rows() {
        let groups = super::arena_components([3, 4, 5, 9, 15].into_iter().collect(), 4, 1);
        assert_eq!(groups, vec![vec![3], vec![4, 5, 9], vec![15]]);
        let rooms = super::arena_components([0, 4, 88, 192].into_iter().collect(), 21, 4);
        assert_eq!(rooms, vec![vec![0, 4, 88], vec![192]]);
    }
}
