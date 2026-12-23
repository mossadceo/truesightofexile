//! Classification works on normalized metadata and component presence.
//! Optional probes stay lazy so ordinary entities do not pay for rare checks.
use crate::game::Kind;

#[derive(Clone, Copy, Default)]
pub(crate) struct Entity<'a> {
    pub path: &'a str,
    pub icon: Option<&'a str>,
    pub known_boss: Option<&'static str>,
    pub boss: bool,
    pub npc: bool,
    pub chest: bool,
    pub shrine: bool,
    pub monster: bool,
    pub friendly: bool,
    pub rarity: Option<u32>,
}

type Style = (&'static str, &'static str);

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Classification {
    pub kind: Kind,
    pub style: &'static str,
    pub label: Option<&'static str>,
}

impl Entity<'_> {
    pub fn classify(
        self,
        mechanic: Option<Style>,
        inactive: impl FnOnce() -> bool,
        hidden: impl FnOnce() -> bool,
    ) -> Option<Classification> {
        let path = self.path;
        let icon = self.icon.unwrap_or_default();
        let mut special = mechanic.filter(|(style, _)| {
            !self.boss || self.known_boss.is_none() || *style == "delirium_boss"
        });
        let objective = quest_label(path);
        let kind = if path.contains("waypoint") {
            Kind::Waypoint
        } else if path.contains("checkpoint") {
            Kind::Checkpoint
        } else if objective.is_some()
            || path.contains("quest")
            || path.contains("rustobelisk")
            || path.contains("obeliskofrust")
            || path.contains("treeofsouls")
        {
            Kind::Quest
        } else if path.contains("areatransition") || path.contains("area_transition") {
            Kind::Exit
        } else if self.boss {
            if special.is_none()
                && (path.contains("pinnacle") || icon.contains("pinnacle"))
                && inactive()
            {
                special = Some(("pinnacle_inactive", "Pinnacle boss (inactive)"));
            }
            Kind::Boss
        } else if let Some((style, _)) = special {
            if style == "delirium_boss" {
                Kind::Boss
            } else {
                Kind::Other
            }
        } else {
            special = self.fallback(hidden);
            if special.is_none() && self.icon.is_none() {
                return None;
            }
            Kind::Other
        };

        let (style, label) = special.unwrap_or_else(|| (kind.style(), ""));
        let label = if !label.is_empty() {
            Some(label)
        } else {
            match kind {
                Kind::Boss => self.known_boss,
                Kind::Waypoint => Some("Waypoint"),
                Kind::Checkpoint => Some("Checkpoint"),
                Kind::Exit => Some("Area exit"),
                Kind::Quest => objective,
                _ => None,
            }
        };
        Some(Classification { kind, style, label })
    }

    fn fallback(self, hidden: impl FnOnce() -> bool) -> Option<Style> {
        if self.npc || self.path.contains("/npc/") {
            Some(if self.path.contains("hooded") {
                ("special_npc", "")
            } else {
                ("npc", "")
            })
        } else if self.chest {
            Some(self.chest_style())
        } else if self.shrine {
            Some(("shrine", "Shrine"))
        } else if self.monster {
            let style = if self.friendly {
                "friendly"
            } else if hidden() || self.icon.is_some_and(|icon| icon.contains("hiddenmonster")) {
                "hidden_monster"
            } else {
                match self.rarity {
                    Some(1) => "magic",
                    Some(2) => "rare",
                    Some(3) => "unique",
                    _ => "normal",
                }
            };
            Some((style, ""))
        } else {
            None
        }
    }

    fn chest_style(self) -> Style {
        if self.path.contains("strongbox") {
            ("strongbox", "Strongbox")
        } else if self.path.contains("breach") {
            ("breach_chest", "Breach Chest")
        } else if self.path.contains("expedition") && self.path.contains("leaguefaction") {
            ("expedition_logbook", "Logbook")
        } else if self.path.contains("expedition") {
            ("expedition_chest", "Expedition Chest")
        } else if self.rarity == Some(2) {
            ("rare_chest", "Rare Chest")
        } else if self.rarity == Some(1) {
            ("magic_chest", "Magic Chest")
        } else {
            ("chest", "Chest")
        }
    }
}

fn quest_label(path: &str) -> Option<&'static str> {
    match path {
        "metadata/terrain/gallows/act4/4_8b/objects/bellexalted" => Some("Bell - Currency"),
        "metadata/chests/spirecorpsechest" => Some("Quest Corpse (+2 Passive Points)"),
        "metadata/terrain/gallows/act2/2_9/objects/trappedchest" => {
            Some("Shifting Vases (Hushed Urn)")
        }
        "metadata/chests/questchests/snakepit/snakeladypotionchest" => Some("Corpse-snake Venom"),
        _ if path.contains("treeofsoulsroots") => Some("Tree of Souls"),
        _ => match path.split('@').next()? {
            "metadata/chests/gallowstutorialchest1" => Some("First Skill Gem"),
            "metadata/monsters/rootedguys/rootedguy04/raisedbranchmonsterlandmark" => {
                Some("Dryadic Ritual (Support gem)")
            }
            _ => None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_boss_beats_a_mechanic_except_for_delirium() {
        let entity = Entity {
            boss: true,
            monster: true,
            path: "metadata/monsters/boss",
            known_boss: Some("Area boss"),
            ..Default::default()
        };
        let classify = |mechanic| {
            entity
                .classify(Some(mechanic), || unreachable!(), || unreachable!())
                .unwrap()
        };
        let boss = classify(("shrine", "Shrine"));
        assert_eq!(
            (boss.kind, boss.style, boss.label),
            (Kind::Boss, "boss", Some("Area boss"))
        );
        let shard = classify(("delirium_boss", "Delirium Shard Boss"));
        assert_eq!((shard.kind, shard.style), (Kind::Boss, "delirium_boss"));
        let pinnacle = Entity {
            icon: Some("pinnacle"),
            ..entity
        }
        .classify(None, || true, || unreachable!())
        .unwrap();
        assert_eq!(pinnacle.style, "pinnacle_inactive");
    }

    #[test]
    fn objectives_take_priority_over_chests_and_npcs() {
        let objective = Entity {
            path: "metadata/chests/gallowstutorialchest1@27",
            chest: true,
            rarity: Some(2),
            ..Default::default()
        };
        let classify = |entity: Entity| {
            entity
                .classify(None, || unreachable!(), || unreachable!())
                .unwrap()
        };
        let gem = classify(objective);
        assert_eq!(
            (gem.kind, gem.label),
            (Kind::Quest, Some("First Skill Gem"))
        );
        let logbook = classify(Entity {
            path: "metadata/chests/expedition/leaguefaction",
            ..objective
        });
        assert_eq!(logbook.style, "expedition_logbook");
        let npc = classify(Entity {
            path: "metadata/npc/quest/hooded",
            npc: true,
            ..Default::default()
        });
        assert_eq!(npc.kind, Kind::Quest);
    }

    #[test]
    fn component_presence_is_distinct_from_a_missing_icon_name() {
        let classify = |entity: Entity| entity.classify(None, || unreachable!(), || true);
        assert!(classify(Entity::default()).is_none());
        assert_eq!(
            classify(Entity {
                icon: Some(""),
                ..Default::default()
            })
            .unwrap()
            .kind,
            Kind::Other
        );
        let monster = Entity {
            monster: true,
            rarity: Some(3),
            ..Default::default()
        };
        assert_eq!(classify(monster).unwrap().style, "hidden_monster");
        let friendly = Entity {
            friendly: true,
            ..monster
        }
        .classify(None, || unreachable!(), || unreachable!())
        .unwrap();
        assert_eq!(friendly.style, "friendly");
    }
}
