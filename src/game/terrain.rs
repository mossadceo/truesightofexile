//! Tile snapshots, walkability and per-cell height reconstruction.
use super::{Game, Position, Session};
use crate::{memory::word, offsets::*};
use std::collections::HashMap;
#[cfg(feature = "diagnostics")]
use {crate::memory::pointer, std::collections::HashSet};

pub struct Grid {
    pub width: usize,
    pub height: usize,
    pub walkable: Vec<u8>,
    pub tile_heights: Vec<f32>,
    pub sub_heights: Vec<i8>,
}

impl Grid {
    pub(super) fn contains_entity(&self, position: Position) -> bool {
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

    pub(super) fn cell_center(&self, cell: [usize; 2]) -> Position {
        let mut position = self.at(cell);
        position.x += 0.5;
        position.y += 0.5;
        position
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

impl Game {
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
    use super::*;
    use crate::game::WorldSession;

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
    fn compressed_elevations_preserve_signed_palette_values() {
        let mut values = [0; 0x45];
        values[0] = 246;
        values[1] = 12;
        values[2] = 0b0000_0010;
        assert_eq!(subtile_height(&values, 0), -10);
        assert_eq!(subtile_height(&values, 1), 12);
        assert_eq!(subtile_height(&values, 528), -10);
    }
}
