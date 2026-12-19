use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub type Rgba = [u8; 4];

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct AtlasSettings {
    pub enabled: bool,
    pub search: String,
    pub only_selected_categories: bool,
    pub hide_intermediate_maps: bool,
    pub groups: Vec<Group>,
    pub path_thickness: f32,
    pub hide_completed: bool,
    pub hide_locked: bool,
    pub show_badges: bool,
    pub show_counts: bool,
    pub show_content: bool,
    pub show_hideout_rewards: bool,
    #[serde(skip_serializing)]
    pub hideout_reward_filter: Vec<String>,
    pub(crate) hideout_rules: super::rewards::Filter,
    pub show_index: bool,
    pub show_icons: bool,
    pub icon_size: f32,
    pub debug_content: bool,
    pub show_border: bool,
    pub border_thickness: f32,
    pub biomes: Vec<Biome>,
    pub biome_filter: [bool; FILTER_BIOMES.len()],
    pub content: BTreeMap<u16, ContentStyle>,
    pub show_graph: bool,
    pub graph_color: Rgba,
    pub graph_offset: [f32; 2],
    pub show_leylines: bool,
    pub leyline_color: Rgba,
    pub leyline_thickness: f32,
    pub show_fog_ships: bool,
    pub ship_size: f32,
    pub predict_ritual: bool,
    pub ritual_planner: bool,
    pub ritual_reward_filter: Vec<String>,
    pub ritual_weights: BTreeMap<String, i32>,
    pub ritual_font_scale: f32,
    // Older profiles store this flag even though Atlas visibility is automatic now.
    pub controller_mode: bool,
    pub base_size: [f32; 2],
    pub nudge: [f32; 2],
    pub scale: f32,
    pub text: Rgba,
    pub background: Rgba,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub kind: GroupKind,
    pub name: String,
    pub stock: BTreeMap<String, bool>,
    pub maps: Vec<String>,
    pub text: Rgba,
    pub background: Rgba,
    pub route: bool,
    pub max_hops: u16,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupKind {
    Search,
    Nexus,
    Mirror,
    Named,
    Custom,
    PlayerHideouts,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Biome {
    pub show: bool,
    pub color: Rgba,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ContentStyle {
    pub show: Option<bool>,
    pub text: Option<Rgba>,
    pub background: Option<Rgba>,
    pub abbreviation: Option<String>,
}

pub const FILTER_BIOMES: [(&str, &str); 16] = [
    ("Вода", "Water"),
    ("Горы", "Mountain"),
    ("Равнина", "Grass"),
    ("Лес", "Forest"),
    ("Болото", "Swamp"),
    ("Пустыня", "Desert"),
    ("Город эзомитов", "Ezomyte City"),
    ("Город фаридунов", "Faridun City"),
    ("Город ваал", "Vaal City"),
    ("Город Разлома", "Breach City"),
    ("Океан", "Ocean"),
    ("Остров", "Island"),
    ("Ориат", "Oriath City"),
    ("Замок каруи", "Karui Castle"),
    ("Замок маракет", "Maraketh Castle"),
    ("Замок эзомитов", "Ezomyte Castle"),
];

// Legacy border palettes have 13 colors. The independent filter also
// covers the three castle biomes added in 1.0.
pub const BIOME_NAMES: &[(&str, &str)] = FILTER_BIOMES.split_at(13).0;

pub fn city_biomes() -> [bool; FILTER_BIOMES.len()] {
    std::array::from_fn(|i| matches!(i, 6..=8))
}

pub fn biome_matches(id: u8, term: &str) -> bool {
    if matches!(term, "city" | "cities" | "город" | "города" | "сити") {
        return city_biomes().get(id as usize) == Some(&true);
    }
    FILTER_BIOMES
        .get(id as usize)
        .is_some_and(|(ru, en)| en.eq_ignore_ascii_case(term) || ru.to_lowercase() == term)
}

const WHITE: Rgba = [255, 255, 255, 255];
const DARK: Rgba = [0, 0, 0, 217];
pub(crate) const QUEST_TARGETS: &str = "The Withered Willow|Monastery of the Keepers|Caer Tarth|The Well of Souls|Ruins of Kingsmarch|Vaal Ruins|Hilda's Campsite|Jado's Campsite|Great Beast|Immured Fury|The Fallen Star|The Chained Beast|Western Enigma Chamber|Eastern Enigma Chamber|The Origin Tower|The Burning Monolith|Simulacrum of Delusion";

impl Default for AtlasSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            search: String::new(),
            only_selected_categories: false,
            hide_intermediate_maps: false,
            groups: stock_groups(),
            path_thickness: 6.0,
            hide_completed: true,
            hide_locked: false,
            show_badges: true,
            show_counts: false,
            show_content: true,
            show_hideout_rewards: true,
            hideout_reward_filter: Vec::new(),
            hideout_rules: super::rewards::Filter::default(),
            show_index: false,
            show_icons: false,
            icon_size: 48.0,
            debug_content: false,
            show_border: true,
            border_thickness: 2.5,
            biome_filter: [false; FILTER_BIOMES.len()],
            biomes: [
                [7, 0, 232, 230],
                [215, 215, 215, 230],
                [0, 235, 85, 230],
                [0, 68, 25, 230],
                [7, 0, 232, 230],
                [204, 132, 0, 230],
                [255, 255, 255, 230],
                [255, 255, 255, 230],
                [222, 167, 0, 255],
                [255, 51, 189, 255],
                [0, 102, 204, 230],
                [51, 179, 153, 230],
                [255, 255, 255, 230],
            ]
            .into_iter()
            .map(|color| Biome { show: true, color })
            .collect(),
            content: BTreeMap::new(),
            show_graph: false,
            graph_color: [255, 255, 255, 89],
            graph_offset: [-10.0, -5.0],
            show_leylines: false,
            leyline_color: [51, 217, 255, 230],
            leyline_thickness: 10.0,
            show_fog_ships: false,
            ship_size: 46.0,
            predict_ritual: false,
            ritual_planner: true,
            ritual_reward_filter: Vec::new(),
            ritual_weights: super::ritual::default_weights(),
            ritual_font_scale: 1.0,
            controller_mode: false,
            base_size: [1920.0, 1080.0],
            nudge: [-8.5, 45.0],
            scale: 0.5,
            text: WHITE,
            background: DARK,
        }
    }
}

impl AtlasSettings {
    pub fn valid(&self) -> bool {
        self.biomes.len() == BIOME_NAMES.len()
            && self
                .groups
                .iter()
                .all(|group| (1..=200).contains(&group.max_hops))
            && (1.0..=8.0).contains(&self.path_thickness)
            && (16.0..=64.0).contains(&self.icon_size)
            && (1.0..=6.0).contains(&self.border_thickness)
            && (1.0..=12.0).contains(&self.leyline_thickness)
            && (16.0..=96.0).contains(&self.ship_size)
            && (0.5..=3.0).contains(&self.ritual_font_scale)
            && (0.5..=3.0).contains(&self.scale)
            && self.base_size.iter().all(|v| (1.0..=16384.0).contains(v))
            && self
                .graph_offset
                .iter()
                .all(|v| (-200.0..=200.0).contains(v))
            && self.nudge.iter().all(|v| (-60.0..=60.0).contains(v))
    }

    pub fn custom_group(&self, name: String) -> Group {
        Group {
            kind: GroupKind::Custom,
            name,
            stock: BTreeMap::new(),
            maps: Vec::new(),
            text: self.text,
            background: self.background,
            route: false,
            max_hops: 15,
        }
    }
}

fn stock_groups() -> Vec<Group> {
    use GroupKind::*;
    let groups = [
        ("Search", Search, WHITE, DARK, "Current search query"),
        (
            "Lineage Maps",
            Named,
            [0, 0, 0, 255],
            [0, 181, 33, 255],
            "Derelict Mansion|Sacred Reservoir|Sealed Vault|The Jade Isles",
        ),
        (
            "Corrupted Nexus",
            Nexus,
            [115, 0, 0, 255],
            DARK,
            "Corrupted Nexus content",
        ),
        (
            "Grand Mirror",
            Mirror,
            [0, 170, 255, 255],
            DARK,
            "Grand Mirror content",
        ),
        (
            "Atlas Progression",
            Named,
            [140, 69, 18, 255],
            DARK,
            "Precursor Tower|Ancient Gateway|The Burning Monolith|Western Gateway|Eastern Gateway|Western Enigma Chamber|Eastern Enigma Chamber|The Origin Tower",
        ),
        ("Quests", Named, [0, 255, 255, 255], DARK, QUEST_TARGETS),
        (
            "Ritual",
            Named,
            [64, 0, 245, 255],
            [255, 255, 255, 217],
            "Caer Tarth|Crux of Nothingness",
        ),
        (
            "Breach",
            Named,
            [255, 51, 189, 255],
            DARK,
            "Hive Colony|Hive Fortress",
        ),
        (
            "Expedition",
            Named,
            [92, 194, 237, 255],
            DARK,
            "Barren Atoll|Bleached Shoals|Craggy Peninsula|Exhumed Ruins|Frigid Bluffs|Grazed Prairie|Lush Isle|Moor of Fallen Skies|Mournful Cliffside|Obscure Island|Scorched Cay|Secluded Temple|Sloughed Gully|Sprawling Jungle|Stagnant Basin|The Chained Beast|The Fallen Star|Tomb of the Fallen Knight|Ruins of Kingsmarch",
        ),
        (
            "Abyss",
            Named,
            [38, 255, 0, 255],
            DARK,
            "The Well of Souls|Abyssal Depths",
        ),
        ("Temple", Named, [222, 166, 0, 255], DARK, "Vaal Ruins"),
        (
            "Citadels",
            Named,
            [255, 0, 0, 255],
            [255, 255, 255, 217],
            "The Copper Citadel|The Iron Citadel|The Stone Citadel|The Matriarch Halls|The Patriarch Halls",
        ),
        (
            "Towers",
            Named,
            DARK,
            [219, 0, 224, 255],
            "Bluff|Lost Towers|Mesa|Sinking Spire|Alpine Ridge",
        ),
        (
            "Good",
            Named,
            [255, 255, 0, 255],
            DARK,
            "Burial Bog|Creek|Rustbowl|Sandspit|Savannah|Steaming Springs|Steppe|Wetlands|Willow",
        ),
        (
            "Unique Maps",
            Named,
            DARK,
            [255, 143, 0, 255],
            "Ancient Gateway|Castaway|Eastern Gateway|Freight|Jado's Campsite|Merchant's Campsite|Moment of Zen|Moor of Fallen Skies|Precursor Tower|Site of the Chosen|The Ezomyte Megaliths|The Fractured Lake|The Silent Cave|The Viridian Wildwood|The Voyage|Untainted Paradise|Vaults of Kamasa|Western Gateway",
        ),
        ("Special", Named, WHITE, DARK, "Ice Cave"),
    ];
    let expedition = [
        "Moor of Fallen Skies",
        "Mournful Cliffside",
        "Obscure Island",
        "Secluded Temple",
        "The Chained Beast",
        "The Fallen Star",
        "Tomb of the Fallen Knight",
        "Ruins of Kingsmarch",
    ];
    groups
        .into_iter()
        .map(|(name, kind, text, background, targets)| Group {
            kind,
            name: name.into(),
            stock: targets
                .split('|')
                .map(|map| {
                    (
                        map.into(),
                        name != "Expedition" || expedition.contains(&map),
                    )
                })
                .collect(),
            maps: Vec::new(),
            text,
            background,
            route: kind == Search,
            max_hops: 15,
        })
        .collect()
}
