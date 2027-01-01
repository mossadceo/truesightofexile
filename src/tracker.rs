use crate::{
    game::{Game, Resources},
    settings::TrackerSettings,
};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Balances {
    pub hiveblood: Option<u32>,
    pub last_known: bool,
    pub gold: Option<u32>,
}

#[derive(Default)]
pub struct Tracker {
    next_read: Option<Instant>,
    character: String,
    hiveblood: Option<u32>,
}

impl Tracker {
    pub fn poll(
        &mut self,
        game: Option<&Game>,
        settings: TrackerSettings,
        now: Instant,
    ) -> Option<Balances> {
        let Some(game) = game.filter(|_| settings.hiveblood || settings.gold) else {
            self.next_read?;
            *self = Self::default();
            return Some(Balances::default());
        };
        if self.next_read.is_some_and(|next| now < next) {
            return None;
        }
        self.next_read = Some(now + Duration::from_millis(250));
        Some(self.record(game.world().and_then(|world| game.resources(world))))
    }

    fn record(&mut self, sample: Option<Resources>) -> Balances {
        let Some(sample) = sample else {
            return Balances::default();
        };
        if self.character != sample.character {
            self.character = sample.character;
            self.hiveblood = None;
        }
        self.hiveblood = sample.hiveblood.or(self.hiveblood);
        Balances {
            hiveblood: self.hiveblood,
            last_known: sample.hiveblood.is_none() && self.hiveblood.is_some(),
            gold: sample.gold,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str, hiveblood: Option<u32>, gold: u32) -> Option<Resources> {
        Some(Resources {
            character: name.into(),
            hiveblood,
            gold: Some(gold),
        })
    }

    #[test]
    fn only_the_same_character_can_reuse_a_balance_after_loading() {
        let mut tracker = Tracker::default();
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
    }

    #[test]
    fn disconnect_and_disabling_both_counters_clear_the_tracker_before_the_next_poll() {
        let now = Instant::now();
        let game = Game::steam_layout_fixture();
        let enabled = TrackerSettings::default();
        let disabled = TrackerSettings {
            hiveblood: false,
            gold: false,
        };
        for (client, settings) in [(None, enabled), (Some(&game), disabled)] {
            let mut tracker = Tracker::default();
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
            assert_eq!(tracker.record(sample("A", None, 0)).hiveblood, None);
        }
    }
}
