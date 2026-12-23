//! The planner, the selected chains and the hovered prediction have different
//! lifetimes. Hovering a different node never re-enumerates the planner.
use super::{Grid, Live, Node, Planner, Selection};
use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

const READ_INTERVAL: Duration = Duration::from_millis(150);

struct Preview {
    start: Grid,
    rewards: BTreeMap<Grid, [Option<usize>; 2]>,
}

#[derive(Default)]
pub(in crate::atlas_revealer) struct Session {
    checked: Option<Instant>,
    live: Option<Live>,
    preview: Option<Preview>,
    pub selection: Selection,
}

impl Session {
    pub fn active(&self) -> bool {
        self.checked.is_some() || self.selection.planner.is_some()
    }

    pub fn reset(&mut self) {
        self.checked = None;
        self.live = None;
        self.preview = None;
        self.selection.replace(None);
    }

    /// Do not display predictions from expired map data. Keep only the choices
    /// to be matched against the next confirmed plan for this panel.
    pub fn suspend(&mut self) {
        self.checked = None;
        self.live = None;
        self.preview = None;
        if self.selection.planner.as_ref().is_some_and(|p| p.ready) {
            self.selection.replace(Some(Arc::new(Planner::default())));
        }
    }

    /// Names can arrive after the chain. Refresh only the visible text while
    /// retaining the same picks, rewards and color slots.
    pub fn observe_nodes(&mut self, before: &[Node], after: &[Node]) {
        let (Some(live), Some(plan)) = (&self.live, &mut self.selection.planner) else {
            return;
        };
        fn labels(nodes: &[Node]) -> impl Iterator<Item = (Grid, &str)> {
            nodes.iter().map(|node| (node.grid, node.name.as_str()))
        }
        if labels(before).ne(labels(after)) {
            Arc::make_mut(plan).label(live.committed.last().copied(), after);
        }
    }

    pub fn update(
        &mut self,
        now: Instant,
        nodes: &[Node],
        planner: bool,
        read: impl FnOnce() -> Option<Live>,
        hover: impl FnOnce() -> Option<Grid>,
    ) {
        let mut replan = self.selection.planner.is_none();
        if self
            .checked
            .is_none_or(|last| now.saturating_duration_since(last) >= READ_INTERVAL)
        {
            self.checked = Some(now);
            let updated = read();
            if updated != self.live {
                self.live = updated;
                self.preview = None;
                replan = true;
            }
        }
        if !planner {
            self.selection.replace(None);
        } else if replan {
            let plan = self
                .live
                .as_ref()
                .map_or_else(Planner::default, |live| live.plan(nodes));
            self.selection.replace(Some(Arc::new(plan)));
        }
        if let Some(live) = &self.live
            && let Some(start) = hover()
        {
            if self.preview.as_ref().is_none_or(|p| p.start != start) {
                self.preview = Some(Preview {
                    start,
                    rewards: live.preview(start),
                });
            }
        } else {
            self.preview = None;
        }
    }

    pub fn preview(&self) -> Option<&BTreeMap<Grid, [Option<usize>; 2]>> {
        self.preview.as_ref().map(|p| &p.rewards)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn line() -> Option<Live> {
        Some(Live {
            seed: 42,
            stats: BTreeMap::new(),
            candidates: BTreeMap::from([([1, 1], vec![[2, 2]]), ([2, 2], vec![[3, 3]])]),
            pending: vec![[1, 1]],
            committed: vec![],
            picks: Some(3),
            blocked: BTreeSet::new(),
        })
    }

    #[test]
    fn late_node_names_relabel_a_selected_chain_without_changing_its_rewards() {
        use crate::atlas_revealer::reader::{State, Widget};

        let mut session = Session::default();
        let mut live = line().unwrap();
        live.committed.push([1, 1]);
        live.picks = Some(2);
        session.update(Instant::now(), &[], true, || Some(live), || None);
        session.selection.toggle(&[[1, 1], [2, 2], [3, 3]]);
        let selected = session.selection.clone();
        assert_eq!(selected.paths.len(), 1);
        let initial = selected.planner.as_ref().unwrap();
        assert_eq!(initial.active.as_deref(), Some("(1, 1)"));
        let nodes = [Node {
            widget: Widget {
                address: 0,
                index: 0,
            },
            grid: [1, 1],
            id: "MapCanal".into(),
            name: "Canal".into(),
            biome: 0,
            state: State::Accessible,
            badges: vec![],
            badge_widgets: vec![],
            recruit_row: None,
            content_labels: vec![],
            tokens: vec![],
        }];
        session.observe_nodes(&[], &nodes);
        let labeled = session.selection.clone();
        let plan = labeled.planner.as_ref().unwrap();
        assert_eq!(plan.active.as_deref(), Some("Canal"));
        assert_eq!(plan.paths[0].label, "Canal → (2, 2) → (3, 3)");
        assert_eq!(plan.paths[0].rewards, initial.paths[0].rewards);
        assert!(Arc::ptr_eq(&selected.paths, &labeled.paths));
        session.observe_nodes(&nodes, &nodes);
        assert!(session.selection.same_as(&labeled));
    }

    #[test]
    fn interrupted_read_hides_predictions_and_reconciles_choices_on_recovery() {
        let mut session = Session::default();
        let now = Instant::now();
        session.update(now, &[], true, line, || Some([1, 1]));
        session.selection.toggle(&[[1, 1], [2, 2], [3, 3]]);
        let color = *session.selection.paths.values().next().unwrap();
        session.update(now + READ_INTERVAL, &[], true, || None, || unreachable!());
        let waiting = session.selection.planner.as_ref().unwrap();
        assert!(waiting.paths.is_empty() && !waiting.ready && session.preview().is_none());
        let mut active = line().unwrap();
        active.committed = vec![[1, 1], [2, 2]];
        active.picks = Some(1);
        session.update(now + 2 * READ_INTERVAL, &[], true, || Some(active), || None);
        assert_eq!(
            *session.selection.paths,
            BTreeMap::from([(vec![[2, 2], [3, 3]], color)])
        );
        session.update(
            now + 3 * READ_INTERVAL,
            &[],
            true,
            || None,
            || unreachable!(),
        );
        session.reset();
        assert!(session.selection.paths.is_empty());
    }

    #[test]
    fn missing_line_mode_clears_the_preview_and_requires_a_fresh_plan() {
        let mut session = Session::default();
        let now = Instant::now();
        session.update(now, &[], true, line, || Some([1, 1]));
        let path = [[1, 1], [2, 2], [3, 3]];
        session.selection.toggle(&path);
        assert!(session.preview().is_some());
        let selected = session.selection.paths.clone();
        session.suspend();
        assert!(session.active() && session.preview().is_none());
        assert!(!session.selection.planner.as_ref().unwrap().ready);
        session.update(now, &[], true, line, || None);
        assert_eq!(session.selection.paths, selected);
        assert!(session.selection.planner.as_ref().unwrap().ready);
        session.suspend();
        session.reset();
        assert!(session.selection.paths.is_empty() && !session.active());
    }

    #[test]
    fn hovering_and_identical_reads_reuse_the_plan_and_selection() {
        let mut session = Session::default();
        let now = Instant::now();
        session.update(now, &[], true, line, || None);
        session.selection.toggle(&[[1, 1], [2, 2], [3, 3]]);
        let selected = session.selection.clone();
        assert_eq!(selected.paths.len(), 1);
        session.update(
            now + Duration::from_millis(30),
            &[],
            true,
            || unreachable!(),
            || Some([1, 1]),
        );
        assert!(session.selection.same_as(&selected));
        assert_eq!(session.preview.as_ref().unwrap().start, [1, 1]);
        session.update(now + READ_INTERVAL, &[], true, line, || Some([2, 2]));
        assert!(session.selection.same_as(&selected));
        assert_eq!(session.preview.as_ref().unwrap().start, [2, 2]);
        session.update(now + READ_INTERVAL, &[], false, || unreachable!(), || None);
        assert!(session.selection.planner.is_none() && session.selection.paths.is_empty());
        assert!(session.preview().is_none());
        assert!(session.active());
        session.reset();
        assert!(!session.active());
    }
}
