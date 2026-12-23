use super::{COLORS, Grid, Planner};
use std::{collections::BTreeMap, sync::Arc};

/// Cheap read-only copy for GPUI. Selections follow the remaining suffix
/// of a chain as the player completes its earlier steps.
#[derive(Clone, Default)]
pub struct Selection {
    pub planner: Option<Arc<Planner>>,
    pub paths: Arc<BTreeMap<Vec<Grid>, usize>>,
}

impl Selection {
    pub fn same_as(&self, other: &Self) -> bool {
        match (&self.planner, &other.planner) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b) && Arc::ptr_eq(&self.paths, &other.paths),
            _ => false,
        }
    }

    pub(in crate::atlas_revealer) fn replace(&mut self, planner: Option<Arc<Planner>>) {
        if self.planner.is_none() && planner.is_none() {
            return;
        }
        // A transient read failure has no chains to paint. Reconcile the
        // user's choices only against a real plan or a confirmed reset.
        if !self.paths.is_empty() && planner.as_ref().is_none_or(|plan| plan.ready) {
            let mut retained = BTreeMap::new();
            if let Some(new) = &planner {
                for chain in &new.paths {
                    if let Some((_, &color)) = self
                        .paths
                        .iter()
                        .find(|(path, _)| path.ends_with(&chain.grid))
                    {
                        retained.insert(chain.grid.clone(), color);
                    }
                }
            }
            self.paths = Arc::new(retained);
        }
        self.planner = planner;
    }

    pub(in crate::atlas_revealer) fn toggle(&mut self, path: &[Grid]) {
        if self.paths.contains_key(path) {
            Arc::make_mut(&mut self.paths).remove(path);
        } else if self
            .planner
            .as_ref()
            .is_some_and(|p| p.paths.iter().any(|chain| chain.grid == path))
        {
            let color = (0..COLORS.len())
                .find(|color| !self.paths.values().any(|used| used == color))
                .unwrap_or(self.paths.len() % COLORS.len());
            Arc::make_mut(&mut self.paths).insert(path.to_vec(), color);
        }
    }
}

#[test]
fn ritual_selection_follows_the_remaining_chain_and_clears_on_exit() {
    use crate::atlas_revealer::ritual::{Chain, Planner};

    let mut selection = Selection::default();
    let path = [[1, 1], [2, 2], [3, 3]];
    let planner = |path: &[[i32; 2]]| {
        Arc::new(Planner {
            ready: true,
            paths: vec![Chain {
                grid: path.to_vec(),
                label: String::new(),
                rewards: vec![[None, None]; path.len() - 1],
            }],
            ..Planner::default()
        })
    };
    selection.replace(Some(planner(&path)));
    selection.toggle(&path);
    let initial_color = selection.paths[path.as_slice()];
    selection.replace(Some(planner(&path[1..])));
    assert_eq!(selection.paths.get(&path[1..]), Some(&initial_color));
    assert!(!selection.paths.contains_key(path.as_slice()));
    selection.replace(None);
    assert!(selection.paths.is_empty());
}
