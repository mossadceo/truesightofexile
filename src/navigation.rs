use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, HashSet},
};

use crate::game::{Grid, Position};

#[derive(Default)]
pub struct RouteSearch {
    queue: BinaryHeap<(Reverse<u32>, u32, u32)>,
    best: HashMap<u32, (u32, u32)>,
    pub limited: bool,
}

const SNAP_RADIUS: usize = crate::offsets::TILE_CELLS * 2;

pub fn rejoin_index(path: &[[usize; 2]], player: Position, reuse: usize) -> usize {
    let distance_to_segment = |pair: &[[usize; 2]]| {
        let [x, y] = pair[0].map(|value| value as f32);
        let [end_x, end_y] = pair[1].map(|value| value as f32);
        let (dx, dy) = (end_x - x, end_y - y);
        let length = dx * dx + dy * dy;
        let t = if length > 0.0 {
            (((player.x - x) * dx + (player.y - y) * dy) / length).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (player.x - x - t * dx).powi(2) + (player.y - y - t * dy).powi(2)
    };
    path.windows(2)
        .enumerate()
        .min_by(|(a, first), (b, second)| {
            distance_to_segment(first)
                .total_cmp(&distance_to_segment(second))
                .then_with(|| b.cmp(a))
        })
        .map_or(reuse, |(index, _)| reuse.max(index + 1))
}

fn contour_run(
    lines: &mut Vec<[Position; 2]>,
    start: &mut Option<Position>,
    x: usize,
    y: usize,
    height: Option<f32>,
) {
    let at = |z| Position {
        x: x as f32,
        y: y as f32,
        z,
    };
    if let Some(from) = *start {
        if height == Some(from.z) {
            return;
        }
        // The new sample belongs to the last cell, not the entire flat run.
        let mut last = from;
        if height.is_some() {
            let end = at(from.z);
            if end.x - from.x > 1.0 {
                last = Position {
                    x: end.x - 1.0,
                    ..end
                };
                lines.push([from, last]);
            } else if end.y - from.y > 1.0 {
                last = Position {
                    y: end.y - 1.0,
                    ..end
                };
                lines.push([from, last]);
            }
        }
        lines.push([last, at(height.unwrap_or(from.z))]);
    }
    *start = height.map(at);
}

impl Grid {
    fn walk(&self, x: usize, y: usize) -> bool {
        x < self.width && y < self.height && self.walkable[y * self.width + x] != 0
    }

    pub fn contours(&self) -> Vec<[Position; 2]> {
        let mut lines = Vec::new();
        // Sweep both axes in row order. Sampling the cell below or right of
        // every boundary would take half the heights from impassable terrain.
        let mut vertical = vec![None; self.width + 1];
        for y in 0..=self.height {
            let mut horizontal = None;
            let mut left = false;
            for (x, column) in vertical.iter_mut().enumerate() {
                let here = self.walk(x, y);
                let above = y > 0 && self.walk(x, y - 1);
                if above != here || horizontal.is_some() {
                    let z = (above != here).then(|| self.at([x, y - usize::from(above)]).z);
                    contour_run(&mut lines, &mut horizontal, x, y, z);
                }
                if left != here || column.is_some() {
                    let z = (left != here).then(|| self.at([x - usize::from(left), y]).z);
                    contour_run(&mut lines, column, x, y, z);
                }
                left = here;
            }
        }
        lines
    }

    pub fn route(
        &self,
        start: Position,
        target: Position,
        doors: &HashSet<[usize; 2]>,
        smooth: bool,
        search: &mut RouteSearch,
        should_stop: impl Fn() -> bool,
    ) -> Vec<[usize; 2]> {
        search.limited = false;
        let Some(start) = self.nearest_walkable(start, doors, true) else {
            return Vec::new();
        };
        let Some(nearest) = self.nearest_walkable(target, doors, false) else {
            return Vec::new();
        };
        if smooth && self.line(start, nearest, doors) {
            return if start == nearest {
                vec![start]
            } else {
                vec![start, nearest]
            };
        }
        let target = [target.x as usize, target.y as usize];
        let delta = |[x, y]: [usize; 2]| (x.abs_diff(target[0]), y.abs_diff(target[1]));
        let (dx, dy) = delta(nearest);
        let closest = dx * dx + dy * dy;
        let to_index = |[x, y]: [usize; 2]| (y * self.width + x) as u32;
        let to_cell = |index: u32| [index as usize % self.width, index as usize / self.width];
        let estimate = |cell| {
            let (dx, dy) = delta(cell);
            (dx.max(dy) * 10 + dx.min(dy) * 4) as u32
        };
        let RouteSearch {
            queue,
            best,
            limited,
        } = search;
        queue.clear();
        best.clear();
        let start = to_index(start);
        queue.push((Reverse(estimate(to_cell(start))), 0, start));
        best.insert(start, (0, start));
        let mut expanded = 0;
        let mut endpoint = None;
        let mut progress = (estimate(to_cell(start)), 0, start);
        while let Some((_, distance, index)) = queue.pop() {
            if distance != best[&index].0 {
                continue;
            }
            let [x, y] = to_cell(index);
            let (dx, dy) = delta([x, y]);
            let proximity = dx * dx + dy * dy;
            if proximity == closest {
                endpoint = Some((proximity, distance, index));
                break;
            }
            if closest != 0
                && dx.max(dy) <= SNAP_RADIUS
                && endpoint.is_none_or(|best| (proximity, distance, index) < best)
            {
                endpoint = Some((proximity, distance, index));
            }
            progress = progress.min((estimate([x, y]), distance, index));
            expanded += 1;
            // Poll the budget in batches so the fast path stays clock-free.
            if expanded > 600_000 || (expanded % 256 == 0 && should_stop()) {
                *limited = true;
                break;
            }
            for next in [
                [x.wrapping_sub(1), y],
                [x + 1, y],
                [x, y.wrapping_sub(1)],
                [x, y + 1],
                [x.wrapping_sub(1), y.wrapping_sub(1)],
                [x + 1, y.wrapping_sub(1)],
                [x.wrapping_sub(1), y + 1],
                [x + 1, y + 1],
            ] {
                if !self.step([x, y], next, doors) {
                    continue;
                }
                let next_index = to_index(next);
                let candidate = distance + if x != next[0] && y != next[1] { 14 } else { 10 };
                let known = best.entry(next_index).or_insert((u32::MAX, 0));
                if candidate < known.0 {
                    *known = (candidate, index);
                    queue.push((Reverse(candidate + estimate(next)), candidate, next_index));
                }
            }
        }
        let Some(mut cursor) = endpoint
            .map(|(_, _, index)| index)
            .or_else(|| (*limited && progress.2 != start).then_some(progress.2))
        else {
            return Vec::new();
        };
        let mut path = Vec::new();
        let mut last_direction = None;
        while cursor != start {
            let parent = best[&cursor].1;
            let direction = cursor as isize - parent as isize;
            if last_direction != Some(direction) {
                path.push(to_cell(cursor));
            }
            last_direction = Some(direction);
            cursor = parent;
        }
        path.push(to_cell(start));
        path.reverse();
        if smooth {
            self.smooth(&path, doors)
        } else {
            path
        }
    }

    fn step(&self, from: [usize; 2], to: [usize; 2], doors: &HashSet<[usize; 2]>) -> bool {
        let pass = |[x, y]: [usize; 2]| self.walk(x, y) || doors.contains(&[x, y]);
        if !pass(to) || (self.at(from).z - self.at(to).z).abs() > 96.0 {
            return false;
        }
        from[0] == to[0] || from[1] == to[1] || pass([from[0], to[1]]) && pass([to[0], from[1]])
    }

    fn line(&self, from: [usize; 2], to: [usize; 2], doors: &HashSet<[usize; 2]>) -> bool {
        Self::walk_segment(from, to, |a, b| self.step(a, b, doors))
    }

    // Preserve the planner's compact turn list. Only the rendered path needs
    // extra vertices at elevation changes, including straight ramps.
    pub fn route_positions(&self, path: &[[usize; 2]]) -> Vec<Position> {
        let mut points = Vec::with_capacity(path.len());
        let Some(&first) = path.first() else {
            return points;
        };
        let mut previous = self.at(first);
        points.push(previous);
        for pair in path.windows(2) {
            let mut slope = None;
            Self::walk_segment(pair[0], pair[1], |_, cell| {
                let current = self.at(cell);
                let rise = current.z - previous.z;
                if slope.is_some_and(|last| last != rise) {
                    points.push(previous);
                }
                slope = Some(rise);
                previous = current;
                true
            });
            if slope.is_some() {
                points.push(previous);
            }
        }
        points
    }

    fn walk_segment(
        from: [usize; 2],
        to: [usize; 2],
        mut visit: impl FnMut([usize; 2], [usize; 2]) -> bool,
    ) -> bool {
        let [mut x, mut y] = from.map(|v| v as i32);
        let [end_x, end_y] = to.map(|v| v as i32);
        let (dx, dy) = ((end_x - x).abs(), -(end_y - y).abs());
        let (sx, sy) = ((end_x - x).signum(), (end_y - y).signum());
        let mut error = dx + dy;
        while (x, y) != (end_x, end_y) {
            let previous = [x as usize, y as usize];
            let step = error * 2;
            if step >= dy {
                error += dy;
                x += sx;
            }
            if step <= dx {
                error += dx;
                y += sy;
            }
            if !visit(previous, [x as usize, y as usize]) {
                return false;
            }
        }
        true
    }

    fn smooth(&self, path: &[[usize; 2]], doors: &HashSet<[usize; 2]>) -> Vec<[usize; 2]> {
        let mut result = vec![path[0]];
        let mut start = 0;
        while start + 1 < path.len() {
            let end = (start + 1..path.len().min(start + 65))
                .rev()
                .find(|&end| self.line(path[start], path[end], doors))
                .unwrap_or(start + 1);
            result.push(path[end]);
            start = end;
        }
        result
    }

    fn nearest_walkable(
        &self,
        position: Position,
        doors: &HashSet<[usize; 2]>,
        from_player: bool,
    ) -> Option<[usize; 2]> {
        if !self.contains(position) {
            return None;
        }
        let (x, y) = (position.x as usize, position.y as usize);
        let pass = |[col, row]: [usize; 2]| self.walk(col, row) || doors.contains(&[col, row]);
        if pass([x, y]) {
            return Some([x, y]);
        }
        (y.saturating_sub(SNAP_RADIUS)..=(y + SNAP_RADIUS).min(self.height - 1))
            .flat_map(|row| {
                (x.saturating_sub(SNAP_RADIUS)..=(x + SNAP_RADIUS).min(self.width - 1))
                    .map(move |col| [col, row])
            })
            .filter(|&cell| pass(cell))
            .filter(|&cell| {
                !from_player
                    || ((self.at(cell).z - position.z).abs() <= 96.0
                        && self.line([x, y], cell, doors))
            })
            .min_by_key(|&[col, row]| col.abs_diff(x).pow(2) + row.abs_diff(y).pow(2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejoin_uses_the_segment_ahead_of_the_player() {
        let path = [[0, 0], [3, 0], [3, 5], [10, 5], [10, 8]];
        let player = Position {
            x: 8.0,
            y: 5.0,
            z: 0.0,
        };
        assert_eq!(rejoin_index(&path, player, 1), 3);
    }

    #[test]
    fn blocked_start_does_not_snap_to_another_floor() {
        let grid = Grid {
            width: 3,
            height: 1,
            walkable: vec![1, 0, 1],
            tile_heights: vec![],
            sub_heights: vec![-20, 0, 0],
        };
        let start = Position {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        };
        assert_eq!(
            grid.route(
                start,
                grid.at([2, 0]),
                &HashSet::new(),
                true,
                &mut RouteSearch::default(),
                || false,
            ),
            [[2, 0]]
        );
    }

    #[test]
    fn expired_search_returns_only_reachable_progress() {
        let grid = Grid {
            width: 400,
            height: 1,
            walkable: vec![1; 400],
            tile_heights: vec![],
            sub_heights: vec![],
        };
        let mut search = RouteSearch::default();
        let path = grid.route(
            grid.at([0, 0]),
            grid.at([399, 0]),
            &HashSet::new(),
            false,
            &mut search,
            || true,
        );
        assert!(search.limited);
        assert_eq!(path, [[0, 0], [255, 0]]);
        let next = grid.route(
            grid.at([1, 0]),
            grid.at([399, 0]),
            &HashSet::new(),
            false,
            &mut search,
            || false,
        );
        assert!(!search.limited);
        assert_eq!(next, [[1, 0], [399, 0]]);
    }

    #[test]
    fn route_uses_opening_in_wall() {
        let grid = Grid {
            width: 5,
            height: 3,
            walkable: vec![1, 1, 0, 1, 1, 1, 1, 0, 1, 1, 1, 1, 1, 1, 1],
            tile_heights: vec![],
            sub_heights: vec![],
        };
        let position = |x| Position { x, y: 0.0, z: 0.0 };
        let route = grid.route(
            position(0.0),
            position(4.0),
            &HashSet::new(),
            true,
            &mut RouteSearch::default(),
            || false,
        );
        assert_eq!(route.first(), Some(&[0, 0]));
        assert_eq!(route.last(), Some(&[4, 0]));
        for pair in route.windows(2) {
            assert!(grid.line(pair[0], pair[1], &HashSet::new()));
        }
    }

    #[test]
    fn route_snaps_blocked_target_to_the_reachable_side() {
        let grid = Grid {
            width: 5,
            height: 3,
            walkable: [1, 1, 0, 1, 1].repeat(3),
            tile_heights: vec![],
            sub_heights: vec![],
        };
        let position = |x| Position { x, y: 1.0, z: 0.0 };
        let mut search = RouteSearch::default();
        for (start, endpoint) in [(4.0, [3, 1]), (0.0, [1, 1])] {
            let route = grid.route(
                position(start),
                position(2.0),
                &HashSet::new(),
                false,
                &mut search,
                || false,
            );
            assert_eq!(route.last(), Some(&endpoint));
        }
    }

    #[test]
    fn contour_has_no_internal_edges() {
        let grid = Grid {
            width: 2,
            height: 1,
            walkable: vec![1, 1],
            tile_heights: vec![],
            sub_heights: vec![],
        };
        let mut edges = grid
            .contours()
            .into_iter()
            .map(|pair| pair.map(|p| [p.x as usize, p.y as usize]))
            .collect::<Vec<_>>();
        edges.sort_unstable();
        assert_eq!(
            edges,
            [
                [[0, 0], [0, 1]],
                [[0, 0], [2, 0]],
                [[0, 1], [2, 1]],
                [[2, 0], [2, 1]]
            ]
        );
    }

    #[test]
    fn contour_keeps_a_long_flat_run_level_until_the_last_cell() {
        for (width, height) in [(8, 1), (1, 8)] {
            let grid = Grid {
                width,
                height,
                walkable: vec![1; 8],
                tile_heights: vec![],
                sub_heights: vec![0, 0, 0, 0, 0, 0, 0, 4],
            };
            let edges = grid.contours();
            let slopes: Vec<_> = edges.iter().filter(|[a, b]| a.z != b.z).collect();
            assert_eq!(slopes.len(), 2);
            for [a, b] in slopes {
                assert_eq!((b.x - a.x) + (b.y - a.y), 1.);
                assert_eq!(if width > 1 { a.x } else { a.y }, 6.);
            }
        }
    }

    #[test]
    fn projected_route_preserves_ramps_and_turns_in_both_directions() {
        let grid = Grid {
            width: 7,
            height: 2,
            walkable: vec![1; 14],
            tile_heights: vec![],
            sub_heights: vec![0, 0, 0, 1, 2, 2, 2, 0, 0, 0, 1, 2, 2, 2],
        };
        let path = [[0, 0], [6, 0], [6, 1]];
        let expected = [[0, 0], [2, 0], [4, 0], [6, 0], [6, 1]].map(|cell| grid.at(cell));
        assert_eq!(grid.route_positions(&path), expected);
        assert_eq!(
            grid.route_positions(&[[6, 1], [6, 0], [0, 0]]),
            expected.into_iter().rev().collect::<Vec<_>>()
        );
        assert!(grid.route_positions(&[]).is_empty());
    }

    #[test]
    fn contour_tracks_walkable_elevation_on_both_sides_of_a_ledge() {
        let grid = Grid {
            width: 3,
            height: 3,
            walkable: vec![0, 0, 0, 1, 1, 0, 0, 0, 0],
            tile_heights: vec![],
            sub_heights: vec![99, 99, 99, 2, 4, 99, 99, 99, 99],
        };
        let edges = grid.contours();
        assert_eq!(edges.len(), 6);
        for [start, end] in edges {
            let z = if start.x == 0.0 { -15.625 } else { -31.25 };
            assert_eq!(start.z, z);
            assert_eq!(end.z, if end.x == 0.0 { -15.625 } else { -31.25 });
        }
    }
}
