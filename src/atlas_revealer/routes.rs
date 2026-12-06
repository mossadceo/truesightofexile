use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::{
    reader::{Grid, Node, Snapshot, State},
    settings::{Group, GroupKind, Rgba},
};

pub struct Routes {
    pub links: BTreeMap<Grid, Vec<Grid>>,
    parent: BTreeMap<Grid, (Option<Grid>, usize)>,
}

impl Routes {
    pub fn same_topology(left: &Snapshot, right: &Snapshot) -> bool {
        let same = |matches: fn(&Node) -> bool| {
            left.nodes
                .iter()
                .filter(|node| matches(node))
                .map(|node| node.grid)
                .eq(right
                    .nodes
                    .iter()
                    .filter(|node| matches(node))
                    .map(|node| node.grid))
        };
        left.edges == right.edges
            && same(terminal_node)
            && same(accessible)
            && same(|node| node.state == State::InProgress)
    }

    pub fn distance(&self, grid: Grid) -> Option<usize> {
        self.parent.get(&grid).map(|&(_, depth)| depth)
    }
    pub fn build(snapshot: &Snapshot) -> Self {
        #[cfg(feature = "diagnostics")]
        let _perf = super::perf::scope("tree");
        let mut links: BTreeMap<Grid, Vec<Grid>> = BTreeMap::new();
        for &[a, b] in &snapshot.edges {
            links.entry(a).or_default().push(b);
            links.entry(b).or_default().push(a);
        }
        let terminal: BTreeSet<_> = snapshot
            .nodes
            .iter()
            .filter(|node| terminal_node(node))
            .map(|node| node.grid)
            .collect();
        let sources = snapshot
            .nodes
            .iter()
            .filter(|node| node.state == State::InProgress)
            .chain(
                snapshot
                    .nodes
                    .iter()
                    .filter(|node| node.state == State::Accessible),
            )
            .filter(|node| !terminal.contains(&node.grid))
            .map(|node| node.grid);
        let parent = Self::trace(&links, sources, &terminal);
        Self { links, parent }
    }

    fn trace(
        links: &BTreeMap<Grid, Vec<Grid>>,
        sources: impl IntoIterator<Item = Grid>,
        terminal: &BTreeSet<Grid>,
    ) -> BTreeMap<Grid, (Option<Grid>, usize)> {
        use std::collections::btree_map::Entry::Vacant;
        let mut parent = BTreeMap::new();
        let mut queue: VecDeque<_> = sources.into_iter().collect();
        for &source in &queue {
            parent.insert(source, (None, 0));
        }
        while let Some(from) = queue.pop_front() {
            if terminal.contains(&from) {
                continue;
            }
            let depth = parent[&from].1 + 1;
            for &to in links.get(&from).into_iter().flatten() {
                if let Vacant(entry) = parent.entry(to) {
                    entry.insert((Some(from), depth));
                    queue.push_back(to);
                }
            }
        }
        parent
    }

    pub fn path(&self, target: Grid, max_hops: u16) -> Option<Vec<Grid>> {
        let mut node = target;
        let mut result = vec![target];
        while let Some(parent) = self.parent.get(&node)?.0 {
            if result.len() > usize::from(max_hops) {
                return None;
            }
            result.push(parent);
            node = parent;
        }
        result.reverse();
        Some(result)
    }
}

fn terminal_node(node: &Node) -> bool {
    node.id.eq_ignore_ascii_case("MapUniqueReactor_04")
        || node.name.eq_ignore_ascii_case("Site of the Chosen")
}

fn accessible(node: &Node) -> bool {
    node.state == State::Accessible
}

pub fn normalize(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub fn query(text: &str) -> Vec<String> {
    text.split(',')
        .map(normalize)
        .filter(|part| !part.is_empty())
        .collect()
}

pub fn matches_search(query: &[String], name: &str, content: &[String]) -> bool {
    if query.is_empty() {
        return true;
    }
    let name = normalize(name);
    query.iter().any(|term| {
        name.contains(term) || content.iter().any(|entry| normalize(entry).contains(term))
    })
}

pub fn group_targets(group: &Group) -> BTreeSet<String> {
    let stock = group.stock.iter().filter_map(|(target, &enabled)| {
        (enabled && group.kind == GroupKind::Named).then_some(target)
    });
    group
        .maps
        .iter()
        .chain(stock)
        .map(|name| normalize(name))
        .filter(|name| !name.is_empty())
        .collect()
}

pub fn matches_group(
    group: &Group,
    targets: &BTreeSet<String>,
    names: &[&str],
    has_search: bool,
    nexus: bool,
    mirror: bool,
) -> bool {
    names.iter().any(|name| targets.contains(*name))
        || (match group.kind {
            GroupKind::Search => has_search,
            GroupKind::Nexus => nexus,
            GroupKind::Mirror => mirror,
            GroupKind::Named | GroupKind::PlayerHideouts | GroupKind::Custom => false,
        } && group.stock.values().any(|&enabled| enabled))
}

pub fn path_color(group: &Group) -> Rgba {
    fn key([r, g, b, _]: Rgba) -> (u8, u32) {
        (
            r.max(g).max(b) - r.min(g).min(b),
            2126 * u32::from(r) + 7152 * u32::from(g) + 722 * u32::from(b),
        )
    }
    if key(group.background) > key(group.text) {
        group.background
    } else {
        group.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_uses_nearest_accessible_start_and_stops_at_terminal_nodes() {
        let grid = |x| [x, 0];
        let links = BTreeMap::from([
            (grid(1), vec![grid(2)]),
            (grid(2), vec![grid(1), grid(3)]),
            (grid(3), vec![grid(2), grid(4), grid(5)]),
            (grid(4), vec![grid(3)]),
            (grid(5), vec![grid(3), grid(6)]),
        ]);
        let parent = Routes::trace(&links, [grid(1), grid(4)], &BTreeSet::from([grid(5)]));
        let routes = Routes { links, parent };
        assert_eq!(routes.path(grid(4), 15), Some(vec![grid(4)]));
        assert_eq!(
            routes.path(grid(5), 2),
            Some(vec![grid(4), grid(3), grid(5)])
        );
        assert_eq!(routes.path(grid(5), 1), None);
        assert_eq!(routes.path(grid(6), 15), None);
    }

    #[test]
    fn query_matches_names_or_content_as_alternatives() {
        let query = query("  Арбитр ,  grand   MIRROR, ");
        assert!(matches_search(&query, "Убежище Арбитра", &[]));
        assert!(matches_search(
            &query,
            "Other",
            &["Contains Grand Mirror".into()]
        ));
        assert!(!matches_search(&query, "Dunes", &["Ritual".into()]));
    }
}
