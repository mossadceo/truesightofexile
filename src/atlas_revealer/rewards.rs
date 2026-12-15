use std::{collections::BTreeMap, sync::LazyLock};

use serde::{Deserialize, Serialize};

use super::routes::normalize;

const NODE_REWARD: usize = 0x3d0;
const REWARD_NAME: usize = 0x1e;
pub const PLAYER_HIDEOUT: &str = "PlayerAtlasHideout";

// EndgamePlayerHideoutRewards (1.0.0.1). Each row starts with the English
// filter name, then the reward IDs for its stack sizes. Retired entries
// keep their name so saved filters still appear in the editor.
pub(crate) const CATALOGUE: &str = include_str!("../../data/hideout-rewards.tsv");
static NAMES: LazyLock<BTreeMap<&str, &str>> = LazyLock::new(|| {
    CATALOGUE
        .lines()
        .flat_map(|line| {
            let mut fields = line.split('\t');
            let name = fields.next().unwrap();
            fields.map(move |id| (id, name))
        })
        .collect()
});

pub(crate) fn catalogue_names() -> impl Iterator<Item = &'static str> {
    CATALOGUE
        .lines()
        .map(|line| line.split('\t').next().unwrap())
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Reward {
    pub id: String,
    pub name: String,
    pub quantity: Option<u32>,
}

impl Reward {
    pub fn read(game: &crate::game::Game, node: usize, node_shift: usize) -> Option<Self> {
        let slot = node + NODE_REWARD + node_shift;
        let direct = game
            .mem
            .pointer(slot)
            .and_then(|row| Self::read_row(game, row));
        if node_shift == 0
            || direct
                .as_ref()
                .is_some_and(|reward| NAMES.contains_key(reward.id.as_str()))
        {
            return direct;
        }
        // The map and area fields changed by different amounts in 1.0.
        // Accept an adjacent variant only with a unique, exact catalogue ID.
        let mut known = [slot - 16, slot - 8, slot + 8, slot + 16]
            .into_iter()
            .filter_map(|field| Self::read_row(game, game.mem.pointer(field)?))
            .filter(|reward| NAMES.contains_key(reward.id.as_str()));
        if let Some(reward) = known.next() {
            return known.all(|other| other.id == reward.id).then_some(reward);
        }
        direct.filter(|reward| reward.name != reward.id)
    }

    fn read_row(game: &crate::game::Game, row: usize) -> Option<Self> {
        let text = |offset| {
            game.mem
                .pointer(row + offset)
                .and_then(|address| game.mem.utf16(address, 128))
                .filter(|text| !text.trim().is_empty() && !text.chars().any(char::is_control))
        };
        let id = text(0)?;
        let label = text(REWARD_NAME);
        Some(Self::new(id, label))
    }

    pub(super) fn new(id: String, label: Option<String>) -> Self {
        let mut name = label
            .as_deref()
            .or_else(|| NAMES.get(id.as_str()).copied())
            .unwrap_or(&id)
            .trim();
        let mut quantity = None;
        if let Some((count, item)) = name.split_once(['x', '×', 'х', 'X'])
            && !item.trim().is_empty()
            && let Some(count) = count
                .trim()
                .replace([',', ' ', '\u{a0}', '\u{202f}'], "")
                .parse::<u32>()
                .ok()
                .filter(|&count| count > 0)
        {
            name = item.trim();
            quantity = Some(count);
        } else if id == "BreachHivebloodx10k" {
            quantity = Some(10_000);
        } else if (label.is_some() || name != id)
            && let Some((_, count)) = id.rsplit_once('x')
        {
            quantity = count.parse::<u32>().ok().filter(|&count| count > 0);
        }
        Self {
            name: name.to_owned(),
            id,
            quantity,
        }
    }

    pub fn key(&self) -> String {
        canonical_name(NAMES.get(self.id.as_str()).copied().unwrap_or(&self.name))
    }

    pub fn label(&self) -> String {
        self.quantity.map_or_else(
            || self.name.clone(),
            |count| format!("{} ×{count}", self.name),
        )
    }
}

pub(crate) fn canonical_name(name: &str) -> String {
    let name = normalize(name);
    match name.as_str() {
        "охотник за головами" => "headhunter".into(),
        "зеркало каландры" => "mirror of kalandra".into(),
        "волшебная кровь" => "mageblood".into(),
        "траншейный звон" => "trenchtimbre".into(),
        "божественная сфера" => "divine orb".into(),
        _ => name,
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub(crate) struct Rule {
    pub enabled: bool,
    pub minimum: u32,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            enabled: false,
            minimum: 1,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub(crate) struct Filter {
    pub items: BTreeMap<String, Rule>,
}

impl Filter {
    pub fn rule(&self, key: &str) -> Rule {
        self.items.get(key).cloned().unwrap_or_else(|| Rule {
            enabled: matches!(
                key,
                "mirror of kalandra"
                    | "mageblood"
                    | "headhunter"
                    | "divine orb"
                    | "hinekora's lock"
                    | "kalandra's touch"
            ),
            ..Rule::default()
        })
    }

    pub fn key(&self, reward: &Reward) -> String {
        let key = reward.key();
        let localized = canonical_name(&reward.name);
        if !self.items.contains_key(&key) && self.items.contains_key(&localized) {
            localized
        } else {
            key
        }
    }

    pub fn show(&self, reward: &Reward) -> bool {
        let rule = self.rule(&self.key(reward));
        rule.enabled && reward.quantity.unwrap_or(1) >= rule.minimum.max(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn localized_rewards_share_the_catalogue_filter() {
        assert_eq!(NAMES.len(), 1289);
        let reward = Reward::new(
            "CurrencyFractureRarex3".into(),
            Some("Сфера раскола".into()),
        );
        let mut filter = Filter::default();
        filter.items.insert(
            "fracturing orb".into(),
            Rule {
                enabled: true,
                minimum: 3,
            },
        );
        assert!(filter.show(&reward));
        assert_eq!(Reward::new(reward.id, None).label(), "Fracturing Orb ×3");
    }

    #[test]
    fn whitelist_defaults_and_individual_thresholds() {
        let mageblood = Reward::new("Mageblood".into(), None);
        let mut filter = Filter::default();
        assert!(filter.show(&mageblood));
        filter.items.insert(
            "mageblood".into(),
            Rule {
                enabled: true,
                minimum: 2,
            },
        );
        assert!(!filter.show(&mageblood));
        assert!(!filter.show(&Reward::new("Chaos Orb".into(), None)));
        assert!(catalogue_names().any(|name| name == "Headhunter"));
        assert!(catalogue_names().any(|name| name == "Exceptional Sword"));
        let fallback = Reward::new("CurrencyModValuesx10".into(), None);
        assert_eq!(fallback.label(), "Divine Orb ×10");
        assert!(filter.show(&fallback));
        let localized = Reward::new(
            "CurrencyModValuesx3".into(),
            Some("3х\u{a0}Божественная сфера".into()),
        );
        assert_eq!(localized.quantity, Some(3));
        assert!(filter.show(&localized));
    }

    #[test]
    fn decodes_live_catalog_labels_without_guessing_quantity() {
        for (id, label, name, count) in [
            ("CurrencyModValuesx1", "Divine Orb", "Divine Orb", Some(1)),
            (
                "CurrencyModValuesx5",
                "5x Divine Orb",
                "Divine Orb",
                Some(5),
            ),
            ("AzmeriRandomIdolx1", "1x Idol", "Idol", Some(1)),
            (
                "HivebloodReward",
                "10,000x Hiveblood",
                "Hiveblood",
                Some(10_000),
            ),
            ("Trenchtimbre", "Trenchtimbre", "Trenchtimbre", None),
        ] {
            let reward = Reward::new(id.into(), Some(label.into()));
            assert_eq!(reward.name, name);
            assert_eq!(reward.quantity, count);
        }
        let unknown = Reward::new("UnknownReward".into(), None);
        assert_eq!(unknown.label(), "UnknownReward");
        assert_eq!(unknown.quantity, None);
    }
}
