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
            .filter(|tag| DELIRIOUS_STATS.contains(&tag.id))
            .max_by_key(|tag| tag.raw >> 16)
    };
    tags.iter().filter(move |tag| {
        debug
            || (!tag.name.is_empty()
                && (!DELIRIOUS_STATS.contains(&tag.id)
                    || highest.is_some_and(|highest| std::ptr::eq(*tag, highest))))
    })
}

pub fn tags(node: &Node) -> Vec<Tag> {
    let mut tags = Vec::new();
    let mut seen = BTreeSet::new();
    for &row in node.badges.iter().filter(|_| !is_hideout(&node.id)) {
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
            if DELIRIOUS_STATS.contains(&(id as u16)) {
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
            } else if id == 0x65f9 {
                tags.push(Tag {
                    id: id as u16,
                    name: format!("{value} Atlas Point"),
                    raw,
                    abbreviation: "",
                    glyph: None,
                });
            } else {
                tags.push(tag(id as u16, raw));
            }
        }
    }
    for raw in &node.content_labels {
        if let Some(flag) = flag(raw)
            && !tags.iter().any(|tag| tag.abbreviation == flag.abbreviation)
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

fn tag(id: u16, raw: u32) -> Tag {
    let badge = match id {
        0x4c5a => 100,
        0x5dfe => 101,
        0x3411 => 102,
        0x2d80 => 103,
        0x336e => 104,
        0x5dff => 105,
        0x592e => 106,
        0x1c43 => 107,
        0x1867 => 108,
        0x3a5f => 109,
        0x64e5 => 112,
        0x0962 => 113,
        0x64e6 => 114,
        0x3210 => 115,
        0x6303 => 116,
        0x6249 => 117,
        0x3dcc => 118,
        0x6352 => 119,
        0x6114 => 120,
        0x0a8c => 121,
        0x153c => 123,
        0x3174 => 124,
        0x0963 => 125,
        0x6231 => 126,
        0x6208 => 129,
        0x3252 => 130,
        0x6357 => 131,
        0x61cc => 132,
        0x5e2d => 133,
        0x0890 => 135,
        0x60c6 => 136,
        0x04d8 => 139,
        0x3899 => 143,
        0x622b => 146,
        0x157f => 147,
        0x634f => 149,
        0x1283 => 150,
        0x4e8a => 151,
        0x6363 => 152,
        0x6506 => 153,
        0x6507 => 154,
        0x6508 => 155,
        0x6509 => 156,
        0x650a => 157,
        0x650b => 158,
        0x55c3 => 159,
        0x5479 => 160,
        0x0550 => 161,
        0x613d => 162,
        0x12bf => 163,
        0x2096 => 165,
        0x615c => 0x6157,
        0x653f => 128,
        0x6764 => 141,
        0x6765 => 142,
        0x6766 => 144,
        0x6767 => 145,
        0x6873 => 103,
        0x6874 => 108,
        0x6875 => 104,
        0x6876 => 107,
        0x6877 => 101,
        0x6a75 => 169,
        0x6a86 => 168,
        0x6290 => 137,
        _ => id,
    };
    let (name, abbreviation, glyph) = match badge {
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
        113 | 140 => ("Monstrous Treasure", "", Some(Glyph::Chest)),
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
        1000 => ("Corruption", "C", Some(Glyph::Corruption)),
        0x6157 => ("Grand Mirror", "", Some(Glyph::Mirror)),
        0x127c => ("Behemoth's Bounty", "", None),
        _ => ("", "", None),
    };
    Tag {
        id: badge,
        name: name.into(),
        raw,
        abbreviation,
        glyph,
    }
}

const DELIRIOUS_STATS: [u16; 2] = [0x685a, 0x685c];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atlas_revealer::reader::{State, Widget};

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
            tokens: vec![[0x685a, 80], [0x685c, 200], [0xff01, 1]],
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
