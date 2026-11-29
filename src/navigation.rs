use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, HashSet},
};

use crate::game::{Grid, Position};

#[derive(Default)]
pub struct RouteSearch {
    queue: BinaryHeap<(Reverse<u32>, u32, u32)>,
    best: HashMap<u32, (u32, u32)>,
}

const SNAP_RADIUS: usize = crate::offsets::TILE_CELLS * 2;

impl Grid {
    fn walk(&self, x: usize, y: usize) -> bool {
        x < self.width && y < self.height && self.walkable[y * self.width + x] != 0
    }

    pub fn contours(&self) -> Vec<[[usize; 2]; 2]> {
        let mut lines = Vec::new();
        for y in 0..=self.height {
            let mut start = None;
            for x in 0..=self.width {
                let edge = (y > 0 && self.walk(x, y - 1)) != self.walk(x, y);
                if edge {
                    start.get_or_insert(x);
                } else if let Some(from) = start.take() {
                    lines.push([[from, y], [x, y]]);
                }
            }
        }
        for x in 0..=self.width {
            let mut start = None;
            for y in 0..=self.height {
                let edge = (x > 0 && self.walk(x - 1, y)) != self.walk(x, y);
                if edge {
                    start.get_or_insert(y);
                } else if let Some(from) = start.take() {
                    lines.push([[x, from], [x, y]]);
                }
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
    ) -> Vec<[usize; 2]> {
        let Some(start) = self.nearest_walkable(start, doors) else {
            return Vec::new();
        };
        let Some(nearest) = self.nearest_walkable(target, doors) else {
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
        let RouteSearch { queue, best } = search;
        queue.clear();
        best.clear();
        let start = to_index(start);
        queue.push((Reverse(estimate(to_cell(start))), 0, start));
        best.insert(start, (0, start));
        let mut expanded = 0;
        let mut endpoint = None;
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
            expanded += 1;
            // shortcut: bound each search, use a hierarchical grid if large areas regularly hit the limit.
            if expanded > 600_000 {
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
        let Some((_, _, mut cursor)) = endpoint else {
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
        if !self.walk(from[0], from[1]) && !doors.contains(&from) {
            return false;
        }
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
            if !self.step(previous, [x as usize, y as usize], doors) {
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
            .min_by_key(|&[col, row]| col.abs_diff(x).pow(2) + row.abs_diff(y).pow(2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            walkable: vec![1, 1, 0, 1, 1].repeat(3),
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
        assert_eq!(
            grid.contours(),
            [
                [[0, 0], [2, 0]],
                [[0, 1], [2, 1]],
                [[0, 0], [0, 1]],
                [[2, 0], [2, 1]]
            ]
        );
    }
}
