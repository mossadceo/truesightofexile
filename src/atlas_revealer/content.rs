use std::collections::BTreeSet;

use super::{Glyph, metadata::is_hideout, reader::Node};

pub struct Tag {
    pub id: u16,
    pub name: String,
    pub raw: u32,
    pub abbreviation: &'static str,
    pub glyph: Option<Glyph>,
}

pub fn display_tags(tags: &[Tag], debug: bool) -> impl Iterator<Item = &Tag> {
    let highest = if debug {
        None
    } else {
        tags.iter()
            .filter(|tag| tag.id == FOG_DEPTH as u16)
            .max_by_key(|tag| tag.raw >> 16)
    };
    tags.iter().filter(move |tag| {
        debug
            || (!tag.name.is_empty()
                && (tag.id != FOG_DEPTH as u16
                    || highest.is_some_and(|highest| std::ptr::eq(*tag, highest))))
    })
}

pub fn tags(node: &Node) -> Vec<Tag> {
    let mut tags = Vec::new();
    let mut seen = BTreeSet::new();
    for &row in node
        .badges
        .iter()
        .filter(|&&row| row == 70 || !is_hideout(&node.id))
    {
        let id = u16::from(row) + 100;
        if seen.insert(u32::from(id)) {
            tags.push(tag(id, u32::from(id)));
        }
    }
    for &id in &node.badge_widgets {
        if seen.insert(id) {
            tags.push(tag(id as u16, id));
        }
    }
    if node.id.starts_with("ExpeditionSubArea") && seen.insert(100) {
        tags.push(tag(100, 100));
    }
    if node.id.starts_with("ExpeditionLogBook") && seen.insert(166) {
        tags.push(tag(166, 166));
    }
    for &[id, value] in &node.tokens {
        let raw = (value.saturating_mul(64).min(0xffff) << 16) | (id & 0xffff);
        if seen.insert(raw) {
            if id == FOG_DEPTH {
                tags.push(Tag {
                    id: id as u16,
                    name: if value == 0 {
                        "Delirious".into()
                    } else {
                        format!("{value}% Delirious")
                    },
                    raw,
                    abbreviation: "",
                    glyph: Some(Glyph::Mirror),
                });
            } else if id == 25967 {
                tags.push(Tag {
                    id: id as u16,
                    name: format!("{value} Atlas Point"),
                    raw,
                    abbreviation: "",
                    glyph: None,
                });
            } else {
                tags.push(tag(token_badge(id).unwrap_or_default(), raw));
            }
        }
    }
    for raw in &node.content_labels {
        if let Some(flag) = flag(raw)
            && !tags.iter().any(|tag| tag.name == flag.name)
        {
            tags.push(flag);
        }
    }
    tags
}

fn flag(raw: &str) -> Option<Tag> {
    let token = raw.trim().to_ascii_lowercase();
    let (id, name, abbreviation, glyph) = match token.as_str() {
        "powerfulmapboss" | "powerful map boss" => {
            (100, "Powerful Map Boss", "B", Some(Glyph::Boss))
        }
        "deadlymapboss" | "deadly map boss" => (2001, "Deadly Map Boss", "DB", Some(Glyph::Boss)),
        "coalescedcorruption" | "coalesced corruption" => {
            (1000, "Corruption", "C", Some(Glyph::Corruption))
        }
        "corrupted boss" => (2002, "Corrupted Nexus", "CN", Some(Glyph::Corruption)),
        "cleansed" => (2003, "Cleansed", "CL", None),
        "containsuniquemap" => (2004, "Unique Map", "U", Some(Glyph::Biome)),
        "containshideout" => (2005, "Hideout", "H", Some(Glyph::Biome)),
        "containswanderingtrader" => (2006, "Wandering Trader", "WT", Some(Glyph::Route)),
        "containsabyss" => (108, "Abyss", "A", Some(Glyph::Abyss)),
        "containsbreach" => (101, "Breach", "Br", Some(Glyph::Breach)),
        "containsdelirium" => (103, "Delirium", "D", Some(Glyph::Mirror)),
        "containsexpedition" => (102, "Expedition", "E", Some(Glyph::Expedition)),
        "containsritual" => (104, "Ritual", "R", Some(Glyph::Ritual)),
        "+1" => (105, "Irradiated", "+1", Some(Glyph::Irradiated)),
        _ => return None,
    };
    Some(Tag {
        id,
        name: name.into(),
        raw: 0,
        abbreviation,
        glyph,
    })
}

// PoE 2 1.0, EndgameMapContent -> Stats. Runtime tokens use the row index
// plus one. Shared stats (extra shrines, strongboxes, etc.) do not identify
// a particular encounter. Widget IDs already use the badge namespace.
fn token_badge(stat: u32) -> Option<u16> {
    Some(match stat {
        19258 => 100,
        23838 | 26616 => 101,
        13092 => 102,
        11428 | 26612 => 103,
        12932 | 26614 => 104,
        23839 => 105,
        22583 => 106,
        7152 | 26615 => 107,
        6169 | 26613 => 108,
        14698 => 109,
        25994 => 111,
        25669 => 112,
        8577 => 113,
        25670 => 114,
        12583 => 115,
        25174 => 116,
        24981 => 117,
        15575 => 118,
        25254 => 119,
        24637 => 120,
        26031 => 121,
        26579 => 122,
        5361 => 123,
        12427 => 124,
        24946 => 126,
        26035 => 127,
        25769 => 128,
        24896 => 129,
        12649 => 130,
        25259 => 131,
        24830 => 132,
        4664 => 140,
        26335 => 141,
        26336 => 142,
        14245 => 143,
        26337 => 144,
        26338 => 145,
        24940 => 146,
        5428 => 147,
        25251 => 149,
        4671 => 150,
        19822 => 151,
        25273 => 152,
        25704 => 153,
        25705 => 154,
        25706 => 155,
        25707 => 156,
        25708 => 157,
        25709 => 158,
        21689 => 159,
        21352 => 160,
        1349 => 161,
        24679 => 162,
        4731 => 163,
        8239 => 165,
        12543 => 167,
        27778 => 168,
        27763 => 169,
        29935 => 210,
        24714 | 26437 => 0x6157,
        _ => return None,
    })
}

fn tag(id: u16, raw: u32) -> Tag {
    let (name, abbreviation, glyph) = match id {
        100 => ("Powerful Map Boss", "B", Some(Glyph::Boss)),
        101 => ("Breach", "Br", Some(Glyph::Breach)),
        102 => ("Expedition", "E", Some(Glyph::Expedition)),
        103 => ("Delirium", "D", Some(Glyph::Mirror)),
        104 => ("Ritual", "R", Some(Glyph::Ritual)),
        105 => ("Irradiated", "+1", Some(Glyph::Irradiated)),
        106 => ("Overrun by the Abyssal", "A", Some(Glyph::Abyss)),
        107 => ("Vaal Beacons", "", Some(Glyph::Vaal)),
        108 => ("Abyss", "A", Some(Glyph::Abyss)),
        109 => ("Notable Location", "", Some(Glyph::Biome)),
        110 => ("Breach City", "", None),
        111 => ("Great Beast", "", Some(Glyph::Hazard)),
        112 => ("Essence Trove", "", Some(Glyph::Essence)),
        113 => ("Monstrous Treasure", "", Some(Glyph::Chest)),
        114 => ("Spirit Guide", "", Some(Glyph::Spirit)),
        115 => ("Arcane Hordes", "", Some(Glyph::Breach)),
        116 => ("Hunting Grounds", "", Some(Glyph::Biome)),
        117 => ("Nature Shrines", "", Some(Glyph::Shrine)),
        118 => ("Crystalised Twinning", "", Some(Glyph::Essence)),
        119 => ("Indomitable Essence", "", Some(Glyph::Essence)),
        120 => ("Azmeri Energisation", "", Some(Glyph::Spirit)),
        121 => ("Spirit Migration", "", Some(Glyph::Spirit)),
        122 => ("Sacred Spirit", "", Some(Glyph::Spirit)),
        123 => ("Ancient Trove", "", Some(Glyph::Chest)),
        124 => ("Twice-Locked Boxes", "", Some(Glyph::Chest)),
        125 => ("Power of Faith", "", Some(Glyph::Shrine)),
        126 => ("Large Congregation", "", Some(Glyph::Shrine)),
        127 => ("Zealous Reverence", "", Some(Glyph::Shrine)),
        128 => ("Persistent Devotion", "", Some(Glyph::Shrine)),
        129 => ("Rites of the Rogues", "", Some(Glyph::Shrine)),
        130 => ("Surprising Alliances", "", Some(Glyph::Breach)),
        131 => ("Azmeri Bloodline", "", Some(Glyph::Spirit)),
        132 => ("Twinned Terrors", "", Some(Glyph::Ritual)),
        133 => ("Scattered Stones", "", Some(Glyph::Ritual)),
        134 => ("Map Area Modified", "", Some(Glyph::Boss)),
        135 => ("Fleeing Exile", "", Some(Glyph::Route)),
        136 => ("Breach Hive", "", Some(Glyph::Breach)),
        137 => ("Simulacrum", "", Some(Glyph::Mirror)),
        138 => ("Chaotic Cacophony", "", Some(Glyph::Breach)),
        139 => ("Affluent Armies", "", Some(Glyph::Boss)),
        141 => ("Trialmaster's Trainee", "", Some(Glyph::Vaal)),
        142 => ("Sekhema's Student", "", Some(Glyph::Biome)),
        143 => ("Azmeri Champion", "", Some(Glyph::Spirit)),
        144 => ("Gigantic Uprising", "", Some(Glyph::Hazard)),
        145 => ("Glimmering Mutation", "", Some(Glyph::Boss)),
        146 => ("Stolen Power", "", Some(Glyph::Ritual)),
        147 => ("Headhunters", "", Some(Glyph::Hazard)),
        148 => ("Swarming Spirits", "", Some(Glyph::Spirit)),
        149 => ("Power Struggle", "", Some(Glyph::Boss)),
        150 => ("Corrupted Mirage", "", Some(Glyph::Mirror)),
        151 => ("Energized Ley Lines", "", Some(Glyph::Breach)),
        152 => ("Exceptional Find", "", Some(Glyph::Boss)),
        153 => ("Water Influence", "", Some(Glyph::Biome)),
        154 => ("Mountain Influence", "", Some(Glyph::Vaal)),
        155 => ("Grass Influence", "", Some(Glyph::Biome)),
        156 => ("Forest Influence", "", Some(Glyph::Forest)),
        157 => ("Swamp Influence", "", Some(Glyph::Biome)),
        158 => ("Desert Influence", "", Some(Glyph::Vaal)),
        159 => ("Immured Fury", "", Some(Glyph::Boss)),
        160 => ("Mirage of Riches", "", Some(Glyph::Boss)),
        161 => ("Wisdom's Teachings", "", Some(Glyph::Boss)),
        162 => ("Tight Pockets", "", Some(Glyph::Boss)),
        163 => ("Fragment of Immortality", "", Some(Glyph::Breach)),
        164 => ("Prosperous Populous", "", Some(Glyph::Boss)),
        165 => ("Echoes of Power", "", Some(Glyph::Breach)),
        166 => ("Grand Expedition", "", Some(Glyph::Expedition)),
        167 => ("Abyssal Depths", "A", Some(Glyph::Abyss)),
        168 => ("Abyssal Fissure", "A", Some(Glyph::Abyss)),
        169 => ("Viridian Wildwood", "", Some(Glyph::Forest)),
        170 => ("Player Hideout", "", Some(Glyph::Biome)),
        171 => ("Player Hideout Modifier", "", None),
        172 => ("Merchant", "", None),
        173 => ("Unique Map", "", None),
        174 => ("Hideout", "", None),
        209 => ("Precursor Tower", "", Some(Glyph::Biome)),
        210 => ("War Supplies", "", Some(Glyph::Chest)),
        1000 if raw == 0x203e8 => ("Corrupted Nexus", "CN", Some(Glyph::Corruption)),
        1000 => ("Corruption", "C", Some(Glyph::Corruption)),
        0x6157 => ("Grand Mirror", "", Some(Glyph::Mirror)),
        140 => ("Behemoth's Bounty", "", None),
        _ => ("", "", None),
    };
    Tag {
        id,
        name: name.into(),
        raw,
        abbreviation,
        glyph,
    }
}

const FOG_DEPTH: u32 = 10586;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atlas_revealer::reader::{State, Widget};

    #[test]
    fn steam_tokens_use_one_based_stat_rows_and_keep_widgets_separate() {
        for (stat, name) in [
            (19258, "Powerful Map Boss"),
            (13092, "Expedition"),
            (26614, "Ritual"),
            (26612, "Delirium"),
            (26616, "Breach"),
            (24714, "Grand Mirror"),
            (4664, "Behemoth's Bounty"),
            (26335, "Trialmaster's Trainee"),
            (26336, "Sekhema's Student"),
            (27778, "Abyssal Fissure"),
        ] {
            assert_eq!(tag(token_badge(stat).unwrap(), stat).name, name);
        }
        assert_eq!(token_badge(2381), None);
        assert_eq!(token_badge(100), None);
        assert_eq!(tag(100, 100).name, "Powerful Map Boss");
    }

    #[test]
    fn nexus_widget_is_distinct_from_generic_corruption() {
        assert_eq!(tag(1000, 0x203e8).name, "Corrupted Nexus");
        assert_eq!(tag(1000, 1000).name, "Corruption");
        assert_ne!(tag(1001, 0x203e9).name, "Corrupted Nexus");
    }

    #[test]
    fn delirium_uses_the_highest_magnitude_and_preserves_raw_diagnostics() {
        let node = Node {
            widget: Widget {
                address: 0,
                index: 0,
            },
            grid: [1, 1],
            id: String::new(),
            name: String::new(),
            biome: 0,
            state: State::Locked,
            badges: Vec::new(),
            badge_widgets: Vec::new(),
            content_labels: Vec::new(),
            tokens: vec![[FOG_DEPTH, 80], [FOG_DEPTH, 200], [0xff01, 1]],
            reward: None,
        };
        let tags = tags(&node);
        assert_eq!(
            display_tags(&tags, false)
                .map(|tag| tag.name.as_str())
                .collect::<Vec<_>>(),
            ["200% Delirious"]
        );
        assert_eq!(display_tags(&tags, true).count(), 3);
    }
}
