use crate::{
    game::{Game, HIVEBLOOD_CAP, Resources},
    profiles::{hiveblood_path, save_hiveblood},
    settings::TrackerSettings,
};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    thread::JoinHandle,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Balances {
    pub hiveblood: Option<u32>,
    pub last_known: bool,
    pub gold: Option<u32>,
}

pub struct Tracker {
    next_read: Option<Instant>,
    hiveblood: BTreeMap<String, u32>,
    path: PathBuf,
    dirty: bool,
    next_save: Option<Instant>,
    writer: Option<JoinHandle<io::Result<()>>>,
}

impl Tracker {
    pub fn open(profile: &Path) -> Self {
        let path = hiveblood_path(profile);
        let mut hiveblood: BTreeMap<String, u32> = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        hiveblood.retain(|name, value| !name.is_empty() && *value <= HIVEBLOOD_CAP);
        Self {
            next_read: None,
            hiveblood,
            path,
            dirty: false,
            next_save: None,
            writer: None,
        }
    }

    pub fn poll(
        &mut self,
        game: Option<&Game>,
        settings: TrackerSettings,
        now: Instant,
    ) -> Option<Balances> {
        let balances = if let Some(game) = game.filter(|_| settings.hiveblood || settings.gold) {
            if self.next_read.is_some_and(|next| now < next) {
                return None;
            }
            self.next_read = Some(now + Duration::from_millis(250));
            Some(self.record(game.world().and_then(|world| game.resources(world))))
        } else {
            self.next_read.take().map(|_| Balances::default())
        };
        self.save_if_due(now);
        balances
    }

    fn record(&mut self, sample: Option<Resources>) -> Balances {
        let Some(sample) = sample else {
            return Balances::default();
        };
        let previous = self.hiveblood.get(&sample.character).copied();
        if let Some(value) = sample.hiveblood
            && previous != Some(value)
        {
            self.hiveblood.insert(sample.character, value);
            self.dirty = true;
        }
        Balances {
            hiveblood: sample.hiveblood.or(previous),
            last_known: sample.hiveblood.is_none() && previous.is_some(),
            gold: sample.gold,
        }
    }

    fn save_if_due(&mut self, now: Instant) {
        if self.writer.as_ref().is_some_and(JoinHandle::is_finished) {
            self.finish_write();
        }
        if !self.dirty || self.writer.is_some() || self.next_save.is_some_and(|due| now < due) {
            return;
        }
        let path = self.path.clone();
        let snapshot = self.hiveblood.clone();
        self.writer = Some(std::thread::spawn(move || save_hiveblood(&path, &snapshot)));
        self.dirty = false;
        self.next_save = Some(now + Duration::from_secs(2));
    }

    fn finish_write(&mut self) {
        if let Some(job) = self.writer.take()
            && !matches!(job.join(), Ok(Ok(())))
        {
            self.dirty = true;
        }
    }
}

impl Drop for Tracker {
    fn drop(&mut self) {
        self.finish_write();
        if self.dirty
            && let Err(error) = save_hiveblood(&self.path, &self.hiveblood)
        {
            eprintln!("Could not save Hiveblood: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(name: &str) -> PathBuf {
        crate::test_dir().join(format!("tracker-{name}-{}.json", std::process::id()))
    }

    fn sample(name: &str, hiveblood: Option<u32>, gold: u32) -> Option<Resources> {
        Some(Resources {
            character: name.into(),
            hiveblood,
            gold: Some(gold),
        })
    }

    #[test]
    fn only_the_same_character_can_reuse_a_balance_after_loading() {
        let path = profile("loading");
        let mut tracker = Tracker::open(&path);
        assert_eq!(tracker.record(sample("A", None, 0)).hiveblood, None);
        let live = tracker.record(sample("A", Some(28_414), 100));
        assert!(!live.last_known);
        assert_eq!(tracker.record(None), Balances::default());
        let hideout = tracker.record(sample("A", None, 200));
        assert_eq!(
            hideout,
            Balances {
                hiveblood: Some(28_414),
                last_known: true,
                gold: Some(200)
            }
        );
        let spent = tracker.record(sample("A", Some(0), 0));
        assert_eq!(spent.hiveblood, Some(0));
        assert!(!spent.last_known);
        assert_eq!(tracker.record(sample("B", None, 20)).hiveblood, None);
        drop(tracker);
        std::fs::remove_file(hiveblood_path(&path)).unwrap();
    }

    #[test]
    fn disconnect_and_disabling_both_counters_hide_but_keep_the_last_reading() {
        let now = Instant::now();
        let game = Game::steam_layout_fixture();
        let enabled = TrackerSettings::default();
        let disabled = TrackerSettings {
            hiveblood: false,
            gold: false,
        };
        let path = profile("disconnect");
        for (client, settings) in [(None, enabled), (Some(&game), disabled)] {
            let mut tracker = Tracker::open(&path);
            assert_eq!(
                tracker.poll(Some(&game), enabled, now),
                Some(Balances::default())
            );
            tracker.record(sample("A", Some(900), 0));
            assert!(tracker.poll(Some(&game), enabled, now).is_none());
            assert_eq!(
                tracker.poll(client, settings, now),
                Some(Balances::default())
            );
            assert_eq!(tracker.record(None), Balances::default());
            assert_eq!(tracker.record(sample("A", None, 0)).hiveblood, Some(900));
        }
        std::fs::remove_file(hiveblood_path(&path)).unwrap();
    }

    #[test]
    fn restart_restores_each_character_and_flushes_spending_during_a_save() {
        let path = profile("restart");
        let now = Instant::now();
        {
            let mut tracker = Tracker::open(&path);
            tracker.record(sample("А", Some(33_739), 123));
            tracker.save_if_due(now);
            tracker.record(sample("А", Some(0), 456));
            tracker.record(sample("B", Some(100_000), 789));
            tracker.save_if_due(now);
        }
        let mut tracker = Tracker::open(&path);
        assert_eq!(tracker.record(None), Balances::default());
        assert_eq!(tracker.record(sample("C", None, 1)).hiveblood, None);
        let cached = tracker.record(sample("А", None, 2));
        assert_eq!(cached.hiveblood, Some(0));
        assert!(cached.last_known);
        assert_eq!(cached.gold, Some(2));
        assert_eq!(
            tracker.record(sample("B", None, 3)).hiveblood,
            Some(100_000)
        );
        assert!(!tracker.record(sample("B", Some(100_000), 4)).last_known);
        assert!(!tracker.dirty);
        assert!(!path.exists());
        std::fs::remove_file(hiveblood_path(&path)).unwrap();
    }

    #[test]
    fn bad_cache_never_shows_a_fabricated_balance_or_blocks_a_live_reading() {
        let path = profile("invalid");
        let cache = hiveblood_path(&path);
        for bytes in ["{", r#"{"A":100001}"#] {
            std::fs::write(&cache, bytes).unwrap();
            let mut tracker = Tracker::open(&path);
            assert_eq!(tracker.record(sample("A", None, 0)).hiveblood, None);
            tracker.record(sample("A", Some(42), 0));
            drop(tracker);
            let mut restored = Tracker::open(&path);
            assert_eq!(restored.record(sample("A", None, 0)).hiveblood, Some(42));
        }
        std::fs::remove_file(cache).unwrap();
    }
}
