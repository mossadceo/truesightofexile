use std::collections::BTreeSet;
use std::{
    collections::BTreeMap,
    io,
    path::PathBuf,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use super::{reader::Grid, rewards::Reward};
use crate::settings::{Language, Settings};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct Discovery {
    pub grid: Grid,
    pub name: String,
    pub reward: Reward,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum RouteStatus {
    #[default]
    Unloaded,
    NoPath,
    Replaced,
    Accessible,
    Route(usize),
    Completed,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct Book {
    atlases: Vec<Atlas>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Atlas {
    name: String,
    #[serde(default)]
    provisional: bool,
    // Grid keys in JSON would otherwise require encoding arrays as strings.
    discoveries: Vec<Discovery>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    anchors: Vec<(Grid, String)>,
    #[serde(default, skip_serializing)]
    target: Option<Grid>,
    #[serde(default)]
    routes: BTreeSet<Grid>,
    #[serde(default)]
    favorites: BTreeSet<Grid>,
    #[serde(default)]
    dismissed: BTreeSet<Grid>,
}

impl Atlas {
    fn compatible(&self, other: &Self) -> bool {
        let maps = other
            .anchors
            .iter()
            .map(|(g, id)| (*g, id.as_str()))
            .collect();
        self.matching_maps(&maps).is_some()
    }
    fn matching_maps(&self, maps: &BTreeMap<Grid, &str>) -> Option<usize> {
        let mut ids = BTreeSet::new();
        for (grid, id) in &self.anchors {
            if let Some(&current) = maps.get(grid) {
                if current != id {
                    return None;
                }
                ids.insert(current);
            }
        }
        Some(ids.len())
    }
}

#[derive(Default)]
pub(crate) struct Journal {
    path: PathBuf,
    book: Book,
    source: Option<Vec<u8>>,
    error: Option<String>,
    read_failed: bool,
    bound: Option<usize>,
    connected: bool,
    live: BTreeMap<Grid, RouteStatus>,
    generation: u64,
    due: Option<Instant>,
    job: Option<(u64, JoinHandle<io::Result<Vec<u8>>>)>,
}

pub(crate) enum DiscoveryAction {
    Route(Grid, bool),
    Favorite(Grid, bool),
    ClearFound(Vec<Grid>),
}

pub(crate) struct JournalView {
    pub discoveries: Vec<(Discovery, RouteStatus)>,
    pub routes: BTreeSet<Grid>,
    pub favorites: BTreeSet<Grid>,
    pub dismissed: BTreeSet<Grid>,
    pub pending_saved: Vec<(Discovery, bool)>,
    pub error: Option<String>,
}

impl Journal {
    pub fn load(path: PathBuf) -> Self {
        let mut journal = Self {
            path,
            ..Self::default()
        };
        let result = Settings::profile_source(&journal.path).and_then(|source| {
            if let Some(bytes) = &source {
                journal.book = serde_json::from_slice(bytes)?;
                for atlas in &mut journal.book.atlases {
                    atlas.routes.extend(atlas.target.take());
                    atlas.discoveries.sort_by_key(|entry| entry.grid);
                    atlas.discoveries.dedup_by_key(|entry| entry.grid);
                }
            }
            journal.source = source;
            Ok(())
        });
        if let Err(error) = result {
            journal.read_failed = true;
            journal.error = Some(error.to_string());
        }
        journal
    }

    pub fn connection(&mut self, connected: bool) {
        self.connected = connected;
        self.bound = None;
        self.live.clear();
    }

    pub fn clear_live(&mut self) -> bool {
        let before = self.live.len();
        self.live.retain(|_, state| *state == RouteStatus::Replaced);
        before != self.live.len()
    }

    fn viewed(&self) -> Option<usize> {
        self.bound
            .or_else(|| self.last_saved(None))
            .or_else(|| self.book.atlases.len().checked_sub(1))
    }

    fn last_saved(&self, except: Option<usize>) -> Option<usize> {
        self.book
            .atlases
            .iter()
            .enumerate()
            .rfind(|(index, atlas)| {
                Some(*index) != except && (!atlas.routes.is_empty() || !atlas.favorites.is_empty())
            })
            .map(|(index, _)| index)
    }

    pub fn routes(&self) -> Vec<Grid> {
        self.bound
            .into_iter()
            .flat_map(|index| self.book.atlases[index].routes.iter().copied())
            .filter(|grid| self.live.get(grid) != Some(&RouteStatus::Replaced))
            .collect()
    }

    pub fn route_names(&self) -> BTreeMap<Grid, String> {
        let Some(atlas) = self.bound.map(|index| &self.book.atlases[index]) else {
            return BTreeMap::new();
        };
        atlas
            .routes
            .iter()
            .filter(|grid| self.live.get(*grid) != Some(&RouteStatus::Replaced))
            .filter_map(|grid| {
                let index = atlas
                    .discoveries
                    .binary_search_by_key(grid, |entry| entry.grid)
                    .ok()?;
                Some((*grid, atlas.discoveries[index].reward.name.clone()))
            })
            .collect()
    }

    pub fn edit_discovery(&mut self, action: DiscoveryAction) {
        let Some(index) = self.viewed() else { return };
        let atlas = &mut self.book.atlases[index];
        let changed = match action {
            DiscoveryAction::Route(grid, enabled) => {
                if enabled {
                    atlas.discoveries.iter().any(|entry| entry.grid == grid)
                        && atlas.routes.insert(grid)
                } else {
                    atlas.routes.remove(&grid)
                }
            }
            DiscoveryAction::Favorite(grid, saved) => {
                if saved {
                    atlas.discoveries.iter().any(|entry| entry.grid == grid)
                        && atlas.favorites.insert(grid)
                } else {
                    if atlas.dismissed.contains(&grid) {
                        atlas.routes.remove(&grid);
                    }
                    atlas.favorites.remove(&grid)
                }
            }
            DiscoveryAction::ClearFound(grids) => {
                let before = (atlas.dismissed.len(), atlas.routes.len());
                // Keep discovery records as evidence for matching the same Atlas on reconnect.
                for grid in grids {
                    atlas.dismissed.insert(grid);
                    if !atlas.favorites.contains(&grid) {
                        atlas.routes.remove(&grid);
                    }
                }
                before != (atlas.dismissed.len(), atlas.routes.len())
            }
        };
        if changed {
            self.changed();
        }
    }

    pub fn observe_maps(
        &mut self,
        observed: impl IntoIterator<Item = Discovery>,
        maps: &BTreeMap<Grid, &str>,
        status: impl Fn(Grid) -> RouteStatus,
    ) -> bool {
        if !self.connected {
            return false;
        }
        let observed: Vec<_> = observed.into_iter().collect();
        let before = self.bound;
        if self
            .bound
            .is_some_and(|i| self.book.atlases[i].matching_maps(maps).is_none())
        {
            self.bound = None;
            self.live.clear();
        }
        // A sparse snapshot can contain no rewards at all. Only trust a unique
        // spatial match with diverse map IDs and no contradictory observations.
        if self.bound.is_none() {
            let mut candidates = self
                .book
                .atlases
                .iter()
                .enumerate()
                .filter(|(_, atlas)| {
                    atlas.matching_maps(maps).is_some_and(|count| count >= 8)
                        && !observed.iter().any(|entry| {
                            atlas
                                .discoveries
                                .binary_search_by_key(&entry.grid, |item| item.grid)
                                .is_ok_and(|at| atlas.discoveries[at].reward.id != entry.reward.id)
                        })
                })
                .map(|(index, _)| index);
            if let Some(index) = candidates.next()
                && candidates.next().is_none()
            {
                self.bound = Some(index);
            }
        }
        let changed = self.merge_observations(observed, maps, status);
        if let Some(index) = self.bound {
            let atlas = &mut self.book.atlases[index];
            if atlas.anchors.is_empty() && maps.len() >= 32 {
                atlas.anchors = maps
                    .iter()
                    .step_by(maps.len().div_ceil(128))
                    .map(|(&grid, &id)| (grid, id.to_owned()))
                    .collect();
                self.changed();
            }
        }
        changed || self.bound != before
    }

    #[cfg(test)]
    fn observe(
        &mut self,
        observed: impl IntoIterator<Item = Discovery>,
        status: impl Fn(Grid) -> RouteStatus,
    ) -> bool {
        self.observe_maps(observed, &BTreeMap::new(), status)
    }

    fn merge_observations(
        &mut self,
        observed: Vec<Discovery>,
        maps: &BTreeMap<Grid, &str>,
        status: impl Fn(Grid) -> RouteStatus,
    ) -> bool {
        let previous_binding = self.bound;

        let mut dirty = false;
        if let Some(index) = self.bound
            && observed.iter().any(|entry| {
                let atlas = &self.book.atlases[index];
                atlas
                    .discoveries
                    .binary_search_by_key(&entry.grid, |item| item.grid)
                    .is_ok_and(|at| atlas.discoveries[at].reward.id != entry.reward.id)
            })
        {
            self.bound = None;
        }
        if self
            .bound
            .is_none_or(|index| self.book.atlases[index].provisional)
        {
            let provisional = self.bound;
            let evidence = observed.iter().chain(
                provisional
                    .into_iter()
                    .flat_map(|i| &self.book.atlases[i].discoveries),
            );
            let mut candidates = self
                .book
                .atlases
                .iter()
                .enumerate()
                .filter(|(index, atlas)| {
                    if Some(*index) == provisional
                        || atlas.matching_maps(maps).is_none()
                        || provisional.is_some_and(|p| !atlas.compatible(&self.book.atlases[p]))
                    {
                        return false;
                    }
                    let mut matching = std::collections::BTreeSet::new();
                    for entry in evidence.clone() {
                        if let Ok(i) = atlas
                            .discoveries
                            .binary_search_by_key(&entry.grid, |item| item.grid)
                        {
                            let saved = &atlas.discoveries[i];
                            if entry.reward.id != saved.reward.id {
                                return false;
                            }
                            matching.insert(entry.grid);
                        }
                    }
                    matching.len() >= 2
                        || provisional.is_some()
                            && atlas.matching_maps(maps).is_some_and(|n| n >= 8)
                })
                .map(|(index, _)| index);
            if let Some(index) = candidates.next()
                && candidates.next().is_none()
            {
                let mut combined = Vec::new();
                let bound = if let Some(previous) = provisional {
                    let temporary = self.book.atlases.remove(previous);
                    let index = index - usize::from(previous < index);
                    combined.extend(temporary.discoveries);
                    let saved = &mut self.book.atlases[index];
                    saved.routes.extend(temporary.routes);
                    saved.favorites.extend(temporary.favorites);
                    saved.dismissed.extend(temporary.dismissed);
                    self.changed();
                    index
                } else {
                    index
                };
                combined.extend(observed);
                self.bound = Some(bound);
                if self.book.atlases[bound].provisional {
                    self.book.atlases[bound].provisional = false;
                    self.changed();
                }
                self.merge_observations(combined, maps, status);
                return true;
            }
            if self.bound.is_none() {
                if observed.is_empty() {
                    return false;
                }
                self.bound = self.book.atlases.iter().rposition(|atlas| {
                    atlas.provisional
                        && atlas.matching_maps(maps).is_some()
                        && atlas.routes.is_empty()
                        && atlas.favorites.is_empty()
                        && atlas.dismissed.is_empty()
                        && atlas.discoveries.len() == observed.len()
                        && observed.iter().all(|entry| {
                            atlas
                                .discoveries
                                .binary_search_by_key(&entry.grid, |item| item.grid)
                                .is_ok_and(|at| atlas.discoveries[at].reward.id == entry.reward.id)
                        })
                });
                if self.bound.is_none() {
                    self.bound = Some(self.book.atlases.len());
                    self.book.atlases.push(Atlas {
                        name: String::new(),
                        provisional: !self.book.atlases.is_empty(),
                        discoveries: Vec::new(),
                        anchors: Vec::new(),
                        target: None,
                        routes: BTreeSet::new(),
                        favorites: BTreeSet::new(),
                        dismissed: BTreeSet::new(),
                    });
                    dirty = true;
                }
            }
        }
        let index = self.bound.unwrap();

        let atlas = &mut self.book.atlases[index];
        for mut entry in observed {
            match atlas
                .discoveries
                .binary_search_by_key(&entry.grid, |item| item.grid)
            {
                Ok(i) => {
                    let before = &mut atlas.discoveries[i];
                    if entry.name.is_empty() {
                        entry.name.clone_from(&before.name);
                    }
                    if entry.reward.id == before.reward.id && entry.reward.quantity.is_none() {
                        entry.reward.quantity = before.reward.quantity;
                    }
                    if entry.reward.id == before.reward.id && entry.reward.name == entry.reward.id {
                        entry.reward.name.clone_from(&before.reward.name);
                    }
                    if entry != *before {
                        *before = entry;
                        dirty = true;
                    }
                }
                Err(i) => {
                    atlas.discoveries.insert(i, entry);
                    dirty = true;
                }
            }
        }
        let live = atlas
            .discoveries
            .iter()
            .filter_map(|entry| {
                let state = match status(entry.grid) {
                    RouteStatus::Unloaded
                        if previous_binding == self.bound
                            && self.live.get(&entry.grid) == Some(&RouteStatus::Replaced) =>
                    {
                        RouteStatus::Replaced
                    }
                    state => state,
                };
                (state != RouteStatus::Unloaded).then_some((entry.grid, state))
            })
            .collect();
        let changed = self.live != live;
        self.live = live;
        if dirty {
            self.changed();
        }
        dirty || changed || self.bound != previous_binding
    }

    pub fn view(&self) -> JournalView {
        let viewed = self.viewed();
        let atlas = viewed.map(|index| &self.book.atlases[index]);
        let provisional = self
            .bound
            .filter(|&index| self.book.atlases[index].provisional);
        let pending_saved = provisional
            .and_then(|index| self.last_saved(Some(index)))
            .map(|index| &self.book.atlases[index])
            .into_iter()
            .flat_map(|atlas| {
                atlas.discoveries.iter().filter_map(|entry| {
                    let pinned = atlas.routes.contains(&entry.grid);
                    (pinned || atlas.favorites.contains(&entry.grid))
                        .then(|| (entry.clone(), pinned))
                })
            })
            .collect();
        let mut dismissed = atlas
            .map(|atlas| atlas.dismissed.clone())
            .unwrap_or_default();
        if let (Some(provisional), Some(atlas)) = (provisional, atlas) {
            let mut matching = self
                .book
                .atlases
                .iter()
                .enumerate()
                .filter(|&(index, _)| index != provisional)
                .filter_map(|(_, saved)| {
                    if !atlas.compatible(saved) {
                        return None;
                    }
                    let mut shared = Vec::new();
                    for entry in &atlas.discoveries {
                        if let Ok(index) = saved
                            .discoveries
                            .binary_search_by_key(&entry.grid, |item| item.grid)
                        {
                            if saved.discoveries[index].reward.id != entry.reward.id {
                                return None;
                            }
                            shared.push(entry.grid);
                        }
                    }
                    (!shared.is_empty()).then_some((saved, shared))
                });
            if let Some((saved, shared)) = matching.next()
                && matching.next().is_none()
            {
                dismissed.extend(shared.into_iter().filter(|grid| {
                    saved.dismissed.contains(grid)
                        && !atlas.routes.contains(grid)
                        && !atlas.favorites.contains(grid)
                }));
            }
        }
        JournalView {
            discoveries: atlas
                .into_iter()
                .flat_map(|atlas| {
                    atlas.discoveries.iter().filter(|entry| {
                        !dismissed.contains(&entry.grid) || atlas.favorites.contains(&entry.grid)
                    })
                })
                .map(|entry| {
                    let status = if viewed == self.bound {
                        self.live.get(&entry.grid).copied().unwrap_or_default()
                    } else {
                        RouteStatus::Unloaded
                    };
                    (entry.clone(), status)
                })
                .collect(),
            routes: atlas.map(|atlas| atlas.routes.clone()).unwrap_or_default(),
            favorites: atlas
                .map(|atlas| atlas.favorites.clone())
                .unwrap_or_default(),
            dismissed,
            pending_saved,
            error: self.error.clone(),
        }
    }

    fn changed(&mut self) {
        self.generation += 1;
        self.due
            .get_or_insert_with(|| Instant::now() + Duration::from_secs(2));
    }

    fn finish(&mut self, now: Instant) {
        let Some((generation, job)) = self.job.take() else {
            return;
        };
        match job
            .join()
            .unwrap_or_else(|_| Err(io::Error::other("Atlas journal worker stopped")))
        {
            Ok(bytes) => {
                self.source = Some(bytes);
                self.error = None;
                if self.generation == generation {
                    self.due = None;
                }
            }
            Err(error) => {
                self.error = Some(error.to_string());
                self.due = Some(now + Duration::from_secs(10));
            }
        }
    }

    pub fn poll(&mut self, now: Instant, lang: Language) -> bool {
        let before = self.error.clone();
        if self.job.as_ref().is_some_and(|(_, job)| job.is_finished()) {
            self.finish(now);
        }
        if !self.read_failed && self.job.is_none() && self.due.is_some_and(|due| now >= due) {
            let path = self.path.clone();
            let book = self.book.clone();
            let expected = self.source.clone();
            self.job = Some((
                self.generation,
                thread::spawn(move || save(path, &book, expected.as_deref(), lang)),
            ));
        }
        before != self.error
    }

    pub fn flush(&mut self, lang: Language) -> Option<String> {
        self.finish(Instant::now());
        if self.due.is_none() {
            return self.error.take();
        }
        if !self.read_failed {
            match save(self.path.clone(), &self.book, self.source.as_deref(), lang) {
                Ok(bytes) => {
                    self.source = Some(bytes);
                    self.due = None;
                    self.error = None;
                    return None;
                }
                Err(error) => self.error = Some(error.to_string()),
            }
        }
        let failure = self.error.take().unwrap_or_default();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let recovery = self.path.with_extension(format!("{stamp}.recovery.json"));
        let message = match save(recovery.clone(), &self.book, None, lang) {
            Ok(_) => format!(
                "{} · {}",
                lang.text("Копия журнала", "Atlas journal recovery copy"),
                recovery.display()
            ),
            Err(error) => format!(
                "{} · {error}",
                lang.text(
                    "Не удалось сохранить копию журнала",
                    "Could not save an Atlas journal recovery copy"
                )
            ),
        };
        Some(format!("{failure}\n{message}"))
    }
}

fn save(
    path: PathBuf,
    book: &Book,
    expected: Option<&[u8]>,
    lang: Language,
) -> io::Result<Vec<u8>> {
    let bytes = serde_json::to_vec(book)?;
    crate::settings_window::write_checked(
        &path,
        &bytes,
        expected,
        lang.text(
            "Журнал Атласа изменён на диске",
            "The Atlas journal changed on disk",
        ),
        lang,
    )?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn reward(x: i32, id: &str) -> Discovery {
        Discovery {
            grid: [x, 0],
            name: "Canal".into(),
            reward: Reward {
                id: id.into(),
                name: id.into(),
                quantity: None,
            },
        }
    }

    #[test]
    fn replaced_hideout_pauses_the_route_without_deleting_the_pin() {
        let mut journal = Journal::default();
        journal.connection(true);
        let target = reward(1, "Divine");
        journal.observe([target.clone()], |_| RouteStatus::Accessible);
        journal.edit_discovery(DiscoveryAction::Route(target.grid, true));
        journal.observe([], |_| RouteStatus::Replaced);
        assert!(journal.routes().is_empty());
        assert!(journal.route_names().is_empty());
        assert!(journal.view().routes.contains(&target.grid));
        journal.clear_live();
        journal.observe([], |_| RouteStatus::Unloaded);
        assert!(journal.routes().is_empty());
        journal.observe([target.clone()], |_| RouteStatus::Accessible);
        assert_eq!(journal.routes(), [target.grid]);
    }

    #[test]
    fn clearing_found_keeps_favorites_and_their_routes() {
        let saved = vec![
            reward(1, "Mageblood"),
            reward(2, "Divine Orb"),
            reward(3, "Headhunter"),
        ];
        let mut journal = Journal::default();
        journal.connection(true);
        journal.observe(saved.clone(), |_| RouteStatus::Route(5));
        for x in 1..=3 {
            journal.edit_discovery(DiscoveryAction::Route([x, 0], true));
        }
        for x in 1..=2 {
            journal.edit_discovery(DiscoveryAction::Favorite([x, 0], true));
        }
        assert_eq!(journal.routes().len(), 3);
        assert!(journal.view().dismissed.is_empty());
        journal.edit_discovery(DiscoveryAction::ClearFound(vec![[1, 0], [2, 0], [3, 0]]));
        journal.observe(saved, |_| RouteStatus::Route(5));
        assert_eq!(journal.routes(), [[1, 0], [2, 0]]);
        assert_eq!(journal.view().dismissed.len(), 3);
        assert_eq!(journal.view().discoveries.len(), 2);
        journal.edit_discovery(DiscoveryAction::Favorite([1, 0], false));
        assert_eq!(journal.routes(), [[2, 0]]);
        assert_eq!(journal.view().discoveries.len(), 1);
    }

    #[test]
    fn separate_atlas_keeps_existing_pin_and_matching_snapshot_restores_it() {
        let saved = vec![reward(1, "Mageblood"), reward(2, "Divine Orb")];
        let mut journal = Journal::default();
        journal.connection(true);
        assert!(journal.observe(saved.clone(), |_| RouteStatus::Route(39)));
        journal.edit_discovery(DiscoveryAction::Route([1, 0], true));
        journal.connection(true);
        assert!(journal.view().routes.contains(&[1, 0]));
        assert!(journal.observe(saved, |_| RouteStatus::Route(39)));
        assert_eq!(journal.routes(), [[1, 0]]);
        journal.connection(true);
        journal.observe([reward(1, "Different")], |_| RouteStatus::Unloaded);
        assert!(journal.routes().is_empty());
        assert!(journal.book.atlases[0].routes.contains(&[1, 0]));
    }

    #[test]
    fn sparse_reconnect_reuses_pending_record_and_keeps_saved_entries_visible() {
        let mut journal = Journal::default();
        let discovered = reward(1, "Mageblood");
        let status = |_| RouteStatus::Accessible;
        journal.connection(true);
        journal.observe([discovered.clone()], status);
        journal.edit_discovery(DiscoveryAction::ClearFound(vec![[1, 0]]));
        journal.edit_discovery(DiscoveryAction::Favorite([1, 0], true));
        journal.edit_discovery(DiscoveryAction::Route([1, 0], true));
        for _ in 0..3 {
            let bytes = serde_json::to_vec(&journal.book).unwrap();
            journal.book = serde_json::from_slice(&bytes).unwrap();
            journal.connection(true);
            journal.observe([discovered.clone()], status);
            assert_eq!(journal.book.atlases.len(), 2);
            assert_eq!(journal.view().pending_saved, [(discovered.clone(), true)]);
            assert!(journal.view().discoveries.is_empty());
            assert!(journal.routes().is_empty());
        }
    }

    #[test]
    fn saved_anchors_recover_a_pin_after_disk_reload() {
        let path = PathBuf::from("target/diagnostics").join(format!(
            "journal-reload-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let ids: Vec<_> = (0..40).map(|i| format!("Map{i}")).collect();
        let maps = ids
            .iter()
            .enumerate()
            .map(|(i, id)| ([i as i32, 1], id.as_str()))
            .collect();
        let mut journal = Journal::load(path.clone());
        journal.connection(true);
        journal.observe_maps([reward(5, "Mageblood")], &maps, |_| RouteStatus::Accessible);
        journal.edit_discovery(DiscoveryAction::Route([5, 0], true));
        assert_eq!(journal.flush(Language::En), None);
        let mut loaded = Journal::load(path.clone());
        std::fs::remove_file(path).unwrap();
        loaded.connection(true);
        loaded.observe_maps([], &maps, |_| RouteStatus::Unloaded);
        assert_eq!(loaded.routes(), [[5, 0]]);
        assert_eq!(loaded.book.atlases.len(), 1);
    }

    #[test]
    fn sparse_atlas_restores_pins_only_with_unique_consistent_maps() {
        let ids: Vec<_> = (0..1000).map(|i| format!("Map{i}")).collect();
        let maps: BTreeMap<_, _> = ids
            .iter()
            .enumerate()
            .map(|(i, id)| ([i as i32, 5], id.as_str()))
            .collect();
        let mut journal = Journal::default();
        let status = |_| RouteStatus::Unloaded;
        journal.connection(true);
        journal.observe_maps([reward(1, "Divine")], &maps, status);
        journal.edit_discovery(DiscoveryAction::Route([1, 0], true));
        assert!(journal.book.atlases[0].anchors.len() <= 128);
        journal.book = serde_json::from_slice(&serde_json::to_vec(&journal.book).unwrap()).unwrap();
        journal.connection(true);
        let mut subset: BTreeMap<_, _> = maps.iter().take(100).map(|(&g, &id)| (g, id)).collect();
        assert!(journal.observe_maps([], &subset, status));
        assert_eq!(journal.routes(), [[1, 0]]);
        subset.insert([0, 5], "MapDifferent");
        journal.observe_maps([], &subset, status);
        assert!(journal.routes().is_empty());
        subset.remove(&[0, 5]);
        journal.book.atlases.push(journal.book.atlases[0].clone());
        journal.observe_maps([], &subset, status);
        assert!(journal.routes().is_empty());
    }

    #[test]
    fn merging_pending_discoveries_keeps_the_latest_known_quantity() {
        let mut journal = Journal::default();
        let mut first = reward(1, "Divine Orb");
        let second = reward(2, "Mageblood");
        let status = |_| RouteStatus::Accessible;
        journal.connection(true);
        journal.observe([first.clone(), second.clone()], status);
        journal.connection(true);
        first.reward.quantity = Some(2);
        journal.observe([first.clone()], status);
        first.reward.quantity = Some(3);
        journal.observe([first, second], status);
        assert_eq!(journal.book.atlases.len(), 1);
        assert_eq!(journal.view().discoveries[0].0.reward.quantity, Some(3));
    }
    #[test]
    fn late_maps_restore_pins_and_conflicting_atlases_stay_separate() {
        let ids: Vec<_> = (0..40).map(|i| format!("Map{i}")).collect();
        let mut maps: BTreeMap<_, _> = ids
            .iter()
            .enumerate()
            .map(|(i, id)| ([i as i32, 1], id.as_str()))
            .collect();
        let mut j = Journal::default();
        let status = |_| RouteStatus::Unloaded;
        j.connection(true);
        j.observe_maps([reward(1, "A"), reward(2, "B")], &maps, status);
        j.edit_discovery(DiscoveryAction::ClearFound(vec![[1, 0]]));
        assert_eq!(j.view().discoveries.len(), 1);
        j.edit_discovery(DiscoveryAction::Route([2, 0], true));
        j.connection(true);
        j.observe([reward(1, "A")], status);
        j.observe_maps([], &maps, status);
        assert_eq!(j.routes(), [[2, 0]]);
        assert_eq!(j.book.atlases.len(), 1);
        j.connection(true);
        maps.insert([0, 1], "MapDifferent");
        j.observe_maps([reward(1, "A")], &maps, status);
        assert_eq!(j.view().discoveries.len(), 1);
        j.observe([reward(2, "B")], status);
        assert_eq!(j.book.atlases.len(), 2);
        assert!(j.routes().is_empty());
    }
}
