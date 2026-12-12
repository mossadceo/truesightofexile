use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::routes::normalize;

const NODE_REWARD: usize = 0x3d0;
const REWARD_NAME: usize = 0x1e;
pub const PLAYER_HIDEOUT: &str = "PlayerAtlasHideout";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Reward {
    pub id: String,
    pub name: String,
    pub quantity: Option<u32>,
}

impl Reward {
    pub fn read(game: &crate::game::Game, node: usize, node_shift: usize) -> Option<Self> {
        let row = game.mem.pointer(node + NODE_REWARD + node_shift)?;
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
        let mut name = label.as_deref().unwrap_or(&id);
        let mut quantity = None;
        if let Some((count, item)) = name.split_once("x ").or_else(|| name.split_once("× "))
            && let Some(count) = count
                .trim()
                .replace([',', ' ', '\u{a0}', '\u{202f}'], "")
                .parse::<u32>()
                .ok()
                .filter(|&count| count > 0)
        {
            name = item;
            quantity = Some(count);
        } else if label.is_some()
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

pub(crate) const CATALOGUE: &str = include_str!("../../data/hideout-rewards.txt");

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

    pub fn show(&self, reward: &Reward) -> bool {
        let rule = self.rule(&canonical_name(&reward.name));
        rule.enabled && reward.quantity.unwrap_or(1) >= rule.minimum.max(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(CATALOGUE.lines().any(|name| name == "Headhunter"));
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
