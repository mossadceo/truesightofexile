//! Static points from tile paths, anchor tables and connected arena cells.
#[cfg(feature = "diagnostics")]
use super::Session;
use super::{Game, Grid, Kind, Point, TERRAIN_POINT_FLAG, readable};
use crate::{
    memory::{pointer, word},
    offsets::{TILE_CELLS, TILE_STRIDE},
};
use std::collections::HashMap;

impl Game {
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
    #[test]
    fn arena_cells_group_by_world_adjacency_without_wrapping_rows() {
        let groups = super::arena_components([3, 4, 5, 9, 15].into_iter().collect(), 4, 1);
        assert_eq!(groups, vec![vec![3], vec![4, 5, 9], vec![15]]);
        let rooms = super::arena_components([0, 4, 88, 192].into_iter().collect(), 21, 4);
        assert_eq!(rooms, vec![vec![0, 4, 88], vec![192]]);
    }
}
