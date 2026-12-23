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
        self.checked.is_some()
    }

    pub fn reset(&mut self) {
        self.checked = None;
        self.live = None;
        self.preview = None;
        self.selection.replace(None);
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
