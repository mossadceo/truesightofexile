mod selection;
mod session;
pub use selection::Selection;
pub(super) use session::Session;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::{
    game::Game,
    memory::{dword, word},
    offsets::UI_FLAGS,
};

use super::{
    metadata::{is_hideout, is_tower, is_unique},
    reader::{Grid, Node, Panel, State, grid},
};

const CANDIDATES: usize = 0x578;
const LINE_SEED: usize = 0x628;
const PENDING: usize = 0x630;
const COMMITTED: usize = 0x648;
// Steam 1.0 uses one-based Stats keys in the active Atlas modifier list.
const EXTRA_MAPS: u32 = 26245;
const SECOND_MOD: u32 = 26246;
const MAX_PATHS: usize = 8192;
const MAX_DEPTH: usize = 16;
pub const TWO_MODS: &str = "[2 mods]";
pub const COLORS: [[u8; 4]; 8] = [
    [99, 235, 210, 255],
    [254, 177, 80, 255],
    [174, 146, 249, 255],
    [137, 221, 109, 255],
    [253, 122, 159, 255],
    [96, 180, 255, 255],
    [249, 219, 94, 255],
    [235, 150, 237, 255],
];

#[derive(PartialEq, Eq)]
pub struct Live {
    seed: u32,
    stats: BTreeMap<u32, i32>,
    candidates: BTreeMap<Grid, Vec<Grid>>,
    pending: Vec<Grid>,
    committed: Vec<Grid>,
    picks: Option<usize>,
    blocked: BTreeSet<Grid>,
}

impl Live {
    pub fn read(game: &Game, panel: Panel, nodes: &[Node]) -> Option<Self> {
        let address = panel.address;
        let field = |offset| address + panel.shift + offset;
        let seed = game.mem.u32(field(LINE_SEED))?;
        let pending = read_grids(game, field(PENDING), 10_000)?;
        let committed = read_grids(game, field(COMMITTED), MAX_DEPTH + 1)?;
        let stats = atlas_stats(game, panel)?;
        let data = span(game, field(CANDIDATES), 68, 65_536)?;
        let candidates: BTreeMap<_, _> = data
            .as_chunks::<68>()
            .0
            .iter()
            .map(|row| {
                let mut choices: Vec<_> = (0..5)
                    .map(|i| grid(row, 8 + i * 12))
                    .filter(|&point| point != [0, 0])
                    .collect();
                choices.sort_unstable();
                (grid(row, 0), choices)
            })
            .collect();
        let blocked = nodes
            .iter()
            .filter(|node| {
                node.state == State::Completed
                    || is_unique(&node.id)
                    || is_hideout(&node.id)
                    || is_tower(&node.id)
            })
            .map(|node| node.grid)
            .collect();
        (!candidates.is_empty()).then_some(Self {
            seed,
            stats,
            candidates,
            pending,
            committed,
            blocked,
            picks: read_pick_counter(game, panel.world_ui),
        })
    }

    fn depth(&self, prefix: usize) -> usize {
        let total = self.picks.map_or_else(
            || {
                5usize.saturating_add(
                    self.stats.get(&EXTRA_MAPS).copied().unwrap_or(0).max(0) as usize
                )
            },
            |left| self.committed.len() + left,
        );
        total.saturating_sub(prefix).min(MAX_DEPTH)
    }

    fn allow(&self, row: &Reward) -> bool {
        row.weight > 0 && (row.condition == 0 || self.stats.contains_key(&(row.condition + 1)))
    }

    fn roll(&self, count: usize, rank: usize) -> [Option<usize>; 2] {
        let seed = [self.seed, count as u32, rank as u32, 0];
        let draw = |stream, excluded: u32| {
            let mut rng = Rng::new([seed[0], seed[1], seed[2], stream]);
            let mut total = 0;
            let mut picked = None;
            for (index, row) in REWARDS.iter().enumerate() {
                if self.allow(row) && row.stat != excluded {
                    total += row.weight;
                    if rng.below(total) < row.weight {
                        picked = Some(index);
                    }
                }
            }
            picked
        };
        let first = draw(0, 0);
        let chance = self
            .stats
            .get(&SECOND_MOD)
            .copied()
            .unwrap_or_default()
            .clamp(0, 100) as u32;
        let second = first
            .filter(|_| {
                chance > 0 && Rng::new([seed[0], seed[1], seed[2], 0x91da3ad9]).below(100) < chance
            })
            .and_then(|index| draw(1, REWARDS[index].stat));
        [first, second]
    }

    fn choices<'a>(&'a self, node: Grid, used: &'a [Grid]) -> impl Iterator<Item = Grid> + 'a {
        self.candidates
            .get(&node)
            .into_iter()
            .flatten()
            .copied()
            .filter(|grid| !used.contains(grid))
    }

    #[cfg(feature = "diagnostics")]
    pub(super) fn probe_outcomes(&self, game: &Game, nodes: &[Node]) {
        for (index, &grid) in self.committed.iter().enumerate().skip(1) {
            let Some(node) = nodes.iter().find(|node| node.grid == grid) else {
                continue;
            };
            let actual = game
                .mem
                .pointer(node.widget.address + 0x420)
                .and_then(|child| game.mem.wstring(child + 0x490))
                .filter(|text| !text.trim().is_empty());
            let prediction = self
                .choices(self.committed[index - 1], &self.committed[..index])
                .position(|candidate| candidate == grid)
                .map(|rank| self.roll(index, rank).map(|reward| reward.map(reward_name)));
            println!(
                "Ritual pick {} {:?} {grid:?}: predicted={prediction:?}, game={actual:?}",
                index + 1,
                node.name
            );
        }
    }

    fn can_finish(&self, path: &mut Vec<Grid>, remaining: usize, budget: &mut usize) -> bool {
        if remaining == 0 {
            return true;
        }
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        let Some(tail) = path.last().and_then(|tail| self.candidates.get(tail)) else {
            return false;
        };
        for &candidate in tail {
            if self.blocked.contains(&candidate) || path.contains(&candidate) {
                continue;
            }
            path.push(candidate);
            let found = self.can_finish(path, remaining - 1, budget);
            path.pop();
            if found {
                return true;
            }
        }
        false
    }

    pub fn preview(&self, start: Grid) -> BTreeMap<Grid, [Option<usize>; 2]> {
        let mut result = BTreeMap::new();
        if !self.pending.is_empty() || !self.committed.is_empty() || self.blocked.contains(&start) {
            return result;
        }
        let depth = self.depth(1);
        let mut queue = VecDeque::from([vec![start]]);
        let mut seen = BTreeSet::from([start]);
        let mut budget = 150_000;
        while let Some(path) = queue.pop_front() {
            if path.len() > depth || result.len() >= 4000 || budget == 0 {
                break;
            }
            let tail = *path.last().unwrap();
            for (rank, next) in self.choices(tail, &path).enumerate() {
                if seen.contains(&next) || self.blocked.contains(&next) {
                    continue;
                }
                let mut child = path.clone();
                child.push(next);
                if self.can_finish(&mut child, depth - path.len(), &mut budget) {
                    seen.insert(next);
                    result.insert(next, self.roll(path.len(), rank));
                    queue.push_back(child);
                }
            }
        }
        result
    }

    pub fn plan(&self, nodes: &[Node]) -> Planner {
        let mut planner = self.enumerate();
        planner.label(self.committed.last().copied(), nodes);
        planner
    }

    fn enumerate(&self) -> Planner {
        let roots: BTreeSet<_> = match self.committed.last() {
            Some(&last) => BTreeSet::from([last]),
            None => self
                .pending
                .iter()
                .copied()
                .filter(|grid| !self.blocked.contains(grid))
                .collect(),
        };
        let mut planner = Planner {
            starts: roots.len(),
            ready: true,
            ..Planner::default()
        };
        let share = (MAX_PATHS / roots.len().max(1)).max(32);
        let prefix = self.committed.len().max(1);
        let depth = self.depth(prefix);
        if depth == 0 || roots.is_empty() {
            return planner;
        }
        let mut rolls = BTreeMap::new();
        let mut budget = 500_000;
        for root in roots {
            let mut path = self.committed.clone();
            if path.is_empty() {
                path.push(root);
            }
            let mut walk = Enumeration {
                live: self,
                prefix,
                depth,
                rolls: &mut rolls,
                max: (planner.paths.len() + share).min(MAX_PATHS),
                budget: &mut budget,
                planner: &mut planner,
            };
            walk.visit(&mut path, &mut Vec::new());
            if planner.paths.len() == MAX_PATHS || budget == 0 {
                planner.capped = true;
                break;
            }
        }
        planner
    }
}

struct Enumeration<'a> {
    live: &'a Live,
    prefix: usize,
    depth: usize,
    rolls: &'a mut BTreeMap<(usize, usize), [Option<usize>; 2]>,
    max: usize,
    budget: &'a mut usize,
    planner: &'a mut Planner,
}

impl Enumeration<'_> {
    fn visit(&mut self, path: &mut Vec<Grid>, rewards: &mut Vec<[Option<usize>; 2]>) {
        if self.planner.paths.len() >= self.max || *self.budget == 0 {
            self.planner.capped = true;
            return;
        }
        *self.budget -= 1;
        if rewards.len() == self.depth {
            let grid = path[self.prefix - 1..].to_vec();
            self.planner.paths.push(Chain {
                grid,
                label: String::new(),
                rewards: rewards.clone(),
            });
            return;
        }
        let tail = *path.last().unwrap();
        let choices: Vec<_> = self.live.choices(tail, path).collect();
        for (rank, next) in choices.into_iter().enumerate() {
            if self.live.blocked.contains(&next) {
                continue;
            }
            if self.planner.paths.len() >= self.max || *self.budget == 0 {
                self.planner.capped = true;
                break;
            }
            let count = path.len();
            let pick = *self
                .rolls
                .entry((count, rank))
                .or_insert_with(|| self.live.roll(count, rank));
            path.push(next);
            rewards.push(pick);
            self.visit(path, rewards);
            rewards.pop();
            path.pop();
        }
    }
}

#[derive(Clone, Default)]
pub struct Planner {
    pub paths: Vec<Chain>,
    pub starts: usize,
    pub active: Option<String>,
    pub capped: bool,
    pub ready: bool,
}

impl Planner {
    fn label(&mut self, active: Option<Grid>, nodes: &[Node]) {
        let names: BTreeMap<_, _> = nodes
            .iter()
            .map(|node| (node.grid, node.name.as_str()))
            .collect();
        self.active = active.map(|grid| grid_name(&names, grid));
        for chain in &mut self.paths {
            chain.label = chain
                .grid
                .iter()
                .map(|&grid| grid_name(&names, grid))
                .collect::<Vec<_>>()
                .join(" → ");
        }
    }
}

#[derive(Clone)]
pub struct Chain {
    pub grid: Vec<Grid>,
    pub label: String,
    pub rewards: Vec<[Option<usize>; 2]>,
}

impl Chain {
    pub fn weight(&self, weights: &BTreeMap<String, i32>) -> i64 {
        self.rewards
            .iter()
            .flatten()
            .flatten()
            .map(|&reward| i64::from(weights.get(REWARDS[reward].name).copied().unwrap_or(0)))
            .sum()
    }

    pub fn matches(&self, filters: &[String]) -> bool {
        filters.is_empty()
            || self.rewards.iter().any(|mods| {
                (mods[1].is_some() && filters.iter().any(|f| f == TWO_MODS))
                    || mods
                        .iter()
                        .flatten()
                        .any(|&reward| filters.iter().any(|f| f == REWARDS[reward].name))
            })
    }
}

fn grid_name(names: &BTreeMap<Grid, &str>, grid: Grid) -> String {
    names
        .get(&grid)
        .filter(|name| !name.is_empty())
        .map_or_else(
            || format!("({}, {})", grid[0], grid[1]),
            |name| (*name).to_owned(),
        )
}

fn span(game: &Game, address: usize, stride: usize, limit: usize) -> Option<Vec<u8>> {
    let span = game.mem.array::<16>(address)?;
    let start = word(&span, 0);
    let bytes = word(&span, 8).checked_sub(start)?;
    if bytes == 0 {
        return Some(Vec::new());
    }
    if !bytes.is_multiple_of(stride) || bytes / stride > limit {
        return None;
    }
    let mut data = vec![0; bytes];
    game.mem.read(start, &mut data).then_some(data)
}

fn read_grids(game: &Game, address: usize, limit: usize) -> Option<Vec<Grid>> {
    Some(
        span(game, address, 8, limit)?
            .as_chunks::<8>()
            .0
            .iter()
            .map(|record| grid(record, 0))
            .collect(),
    )
}

pub(super) fn atlas_stats(game: &Game, panel: Panel) -> Option<BTreeMap<u32, i32>> {
    let pointer = game.mem.pointer(panel.address + 0x308)?;
    let object = game.mem.pointer(pointer + 0x1b0)?;
    let stats = game.mem.pointer(object + 0x3ca8)?;
    let bytes = span(game, stats + 0x418, 40, 8192)?;
    let values: BTreeMap<_, _> = bytes
        .as_chunks::<40>()
        .0
        .iter()
        .filter_map(|record| {
            let key = dword(record, 0);
            let value = dword(record, 8) as i32;
            (key != 0 && value != 0).then_some((key, value))
        })
        .collect();
    Some(values)
}

fn read_pick_counter(game: &Game, world_ui: usize) -> Option<usize> {
    let counter = game.child(game.child(world_ui, 2)?, 0)?;
    if game.mem.u32(counter + UI_FLAGS)? != 0x502ee1 || game.ui_visibility(counter) != Some(true) {
        return None;
    }
    let text = game.mem.wstring(counter + 0x490)?;
    text.split(|c: char| !c.is_ascii_digit())
        .find(|part| !part.is_empty())?
        .parse()
        .ok()
        .filter(|value| (1..=20).contains(value))
}

// PoE's TinyMT transition uses right/left shifts where the reference uses left/right.
struct Rng([u32; 4]);

impl Rng {
    fn new(words: [u32; 4]) -> Self {
        let mut s = [0x40336052u32, 0xcfa3723c, 0x3cac5f71, 0x3793fdff];
        for (step, seed) in words.into_iter().chain([0; 3]).enumerate() {
            let i = (step + 1) % 4;
            let a = (i + 1) % 4;
            let b = (i + 2) % 4;
            let mix = s[a] ^ s[i] ^ s[(i + 3) % 4];
            let mix = (mix ^ (mix >> 27)).wrapping_mul(1_664_525);
            s[a] = s[a].wrapping_add(mix);
            s[i] = mix.wrapping_add(i as u32).wrapping_add(seed);
            s[b] = s[b].wrapping_add(s[i]);
        }
        for i in [0, 1, 2, 3] {
            let a = (i + 1) % 4;
            let b = (i + 2) % 4;
            let mix = s[a].wrapping_add(s[i]).wrapping_add(s[(i + 3) % 4]);
            let mix = (mix ^ (mix >> 27)).wrapping_mul(1_566_083_941);
            s[i] = mix.wrapping_sub(i as u32);
            s[a] ^= mix;
            s[b] ^= s[i];
        }
        let mut rng = Self(s);
        for _ in 0..8 {
            rng.draw();
        }
        rng
    }

    fn draw(&mut self) -> u32 {
        let [a, b, c, d] = self.0;
        let x = (a & 0x7fffffff) ^ b ^ c;
        let y = d ^ (d << 1);
        let next = x ^ (x >> 1) ^ y;
        let odd = (next & 1).wrapping_neg();
        let third = (next << 10) ^ y ^ (odd & 0xfc78ff1f);
        self.0 = [b, c ^ (odd & 0x8f7011ee), third, next];
        let mix = b.wrapping_add(third >> 8);
        mix ^ next ^ ((mix & 1).wrapping_neg() & 0x3793fdff)
    }

    fn below(&mut self, limit: u32) -> u32 {
        if limit <= 1 {
            return 0;
        }
        let usable = (1u64 << 32) / u64::from(limit) * u64::from(limit);
        loop {
            let value = self.draw();
            if u64::from(value) < usable {
                return value % limit;
            }
        }
    }
}

struct Reward {
    name: &'static str,
    stat: u32,
    condition: u32,
    weight: u32,
    score: i32,
}

mod rewards;
use rewards::REWARDS;

#[cfg(feature = "diagnostics")]
pub(super) fn valid_reward(index: usize) -> bool {
    index < REWARDS.len()
}

pub fn reward_name(index: usize) -> &'static str {
    REWARDS[index].name
}

pub fn default_weights() -> BTreeMap<String, i32> {
    REWARDS
        .iter()
        .filter(|row| row.score != 0)
        .map(|row| (row.name.to_owned(), row.score))
        .collect()
}

pub fn reward_names() -> &'static [&'static str] {
    static NAMES: std::sync::LazyLock<Vec<&'static str>> = std::sync::LazyLock::new(|| {
        std::iter::once(TWO_MODS)
            .chain(
                REWARDS
                    .iter()
                    .filter(|row| row.weight > 0)
                    .map(|row| row.name)
                    .collect::<BTreeSet<_>>(),
            )
            .collect()
    });
    &NAMES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ritual_generator_matches_the_reference_sequence() {
        let mut rng = Rng::new([0x12345678, 2, 1, 0]);
        assert_eq!(
            [rng.draw(), rng.draw(), rng.draw()],
            [0x7a7e09ca, 0x348cae1d, 0x79a9c147]
        );
    }

    #[test]
    fn planner_excludes_dead_ends_without_shifting_candidate_ranks() {
        let start = [1, 1];
        let blocked = [1, 2];
        let next = [2, 2];
        let dead_end = [3, 1];
        let goal = [2, 3];
        let mut live = Live {
            seed: 42,
            stats: BTreeMap::from([(SECOND_MOD, 100)]),
            candidates: BTreeMap::from([
                (start, vec![blocked, next, dead_end]),
                (next, vec![goal]),
            ]),
            pending: vec![start],
            committed: Vec::new(),
            picks: Some(3),
            blocked: BTreeSet::from([blocked]),
        };
        let planner = live.plan(&[]);
        let mageblood = REWARDS.iter().find(|r| r.name == "Mageblood").unwrap();
        assert!(!live.allow(mageblood));
        live.stats.insert(25808, 1);
        assert!(live.allow(mageblood));
        live.stats.remove(&25808);
        assert_eq!(planner.paths.len(), 1);
        let chain = &planner.paths[0];
        assert_eq!(chain.grid, [start, next, goal]);
        assert_eq!(chain.rewards[0], live.roll(1, 1));
        let [Some(first), Some(second)] = chain.rewards[0] else {
            panic!("two mods expected")
        };
        assert_ne!(REWARDS[first].stat, REWARDS[second].stat);
        live.pending.clear();
        assert_eq!(
            live.preview(start).keys().copied().collect::<Vec<_>>(),
            [next, goal]
        );
    }
}
