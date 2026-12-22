use crate::route_presets::{Preset, PresetBook};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io, path::Path};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Ru,
    En,
}

impl Language {
    pub fn text(self, russian: &'static str, english: &'static str) -> &'static str {
        match self {
            Self::Ru => russian,
            Self::En => english,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    #[serde(default)]
    pub language: Language,
    pub auto_connect: bool,
    pub atlas: String,
    #[serde(default)]
    pub atlas_revealer: crate::atlas_revealer::settings::AtlasSettings,
    #[serde(default)]
    pub expedition: crate::expedition::Settings,
    pub hide_hubs: bool,
    pub hide_sleeping: bool,
    pub auto_coop: bool,
    pub contour: bool,
    pub settings_hotkey: String,
    pub large: MapSettings,
    pub mini: MapSettings,
    pub large_clip: Option<[i32; 4]>,
    pub contour_in_clip: bool,
    pub poi_in_clip: bool,
    pub show_routes: bool,
    pub routes: RouteSettings,
    #[serde(default)]
    pub route_presets: PresetBook,
    pub styles: BTreeMap<String, Style>,
    pub uniform_icons: bool,
    pub uniform_icon_size: u8,
    pub rules: Vec<Rule>,
    pub landmarks: Vec<Landmark>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MapSettings {
    pub scale: f32,
    pub offset: [f32; 2],
    pub icon_scale: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RouteSettings {
    pub selected: bool,
    pub multiple: bool,
    pub smooth: bool,
    pub thickness: u8,
    pub hide_reached: bool,
    pub reached_distance: u16,
    pub interval_ms: u64,
    pub full_interval_ms: u64,
    pub reuse_segments: usize,
    pub hide_sockets_near: bool,
    pub socket_offset: [i32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Style {
    pub show: bool,
    pub cell: Option<[u8; 2]>,
    pub size: u8,
    pub path: bool,
    pub color: [u8; 3],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub prefix: String,
    pub rarity: Option<u32>,
    pub component: Option<String>,
    pub mod_contains: Option<String>,
    pub stat: Option<[i32; 2]>,
    pub style: String,
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Landmark {
    pub area: String,
    pub tile: String,
    pub anchor: [u8; 2],
    pub label: String,
    pub style: String,
}

impl Default for MapSettings {
    fn default() -> Self {
        Self {
            scale: 1.0,
            offset: [0.0; 2],
            icon_scale: 1.0,
        }
    }
}

impl Default for RouteSettings {
    fn default() -> Self {
        Self {
            selected: true,
            multiple: false,
            smooth: true,
            thickness: 2,
            hide_reached: true,
            reached_distance: 50,
            interval_ms: 80,
            full_interval_ms: 3000,
            reuse_segments: 3,
            hide_sockets_near: true,
            socket_offset: [0, 0],
        }
    }
}

impl Default for Style {
    fn default() -> Self {
        Self {
            show: true,
            cell: None,
            size: 16,
            path: false,
            color: [77, 213, 220],
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        let profile = serde_json::from_str(crate::resources::DEFAULT_PROFILE)
            .expect("bundled default profile must be valid JSON");
        Self::from_value(profile).expect("bundled default profile must contain valid settings")
    }
}

impl Settings {
    pub fn profile_source(path: &Path) -> io::Result<Option<Vec<u8>>> {
        match fs::read(path) {
            Ok(source) => Ok(Some(source)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn from_source(
        path: &Path,
        source: Option<&[u8]>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let Some(source) = source else {
            return Ok(Self::default());
        };
        let input: serde_json::Value = serde_json::from_slice(source)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        Self::from_profile(input).map_err(|error| format!("{}: {error}", path.display()).into())
    }

    #[cfg(test)]
    pub fn read(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        Self::from_source(path, Self::profile_source(path)?.as_deref())
    }

    fn from_profile(mut input: serde_json::Value) -> Result<Self, Box<dyn std::error::Error>> {
        if let Some(atlas) = input
            .get_mut("atlas_revealer")
            .and_then(serde_json::Value::as_object_mut)
        {
            if let Some(groups) = atlas
                .get_mut("groups")
                .and_then(serde_json::Value::as_array_mut)
            {
                groups.retain(|group| group["kind"] != "player_hideouts");
            }
            for removed in [
                "show_hideout_rewards",
                "hideout_reward_filter",
                "hideout_rules",
                "show_fog_ships",
                "ship_size",
                "show_leylines",
                "leyline_color",
                "leyline_thickness",
            ] {
                atlas.remove(removed);
            }
        }
        if let Some(routes) = input
            .get_mut("routes")
            .and_then(serde_json::Value::as_object_mut)
        {
            routes.remove("straight");
            if routes
                .get("interval_ms")
                .and_then(serde_json::Value::as_u64)
                == Some(250)
            {
                routes.remove("interval_ms");
            }
        }
        if let Some(object) = input.as_object_mut() {
            if let Some(serde_json::Value::Bool(enabled)) = object.remove("coop") {
                object.entry("auto_coop").or_insert(enabled.into());
            }
            for removed in [
                "hide_background",
                "hide_paused",
                "hide_panels",
                "contour_color",
                "label_background",
                "terrain_labels",
                "label_color",
            ] {
                object.remove(removed);
            }
        }
        let mut merged = serde_json::to_value(Self::default())?;
        merged.as_object_mut().unwrap().remove("route_presets");
        merged.as_object_mut().unwrap().remove("atlas_revealer");
        merge(&mut merged, input);
        let mut settings = Self::from_value(merged)?;
        let weights = &mut settings.atlas_revealer.ritual_weights;
        let defaults = crate::atlas_revealer::ritual::default_weights();
        let mut previous_defaults = defaults.clone();
        for (reward, score) in [
            ("Omen of Dextral Erasure", 2444),
            ("Omen of Dextral Crystallisation", 199),
            ("Omen of Sinistral Crystallisation", 3044),
        ] {
            previous_defaults.insert(reward.into(), score);
        }
        if *weights == previous_defaults {
            *weights = defaults;
        }
        match settings.route_presets.active {
            Preset::Personal(_) => settings.remember_route_preset(),
            preset => settings.apply_route_preset(preset),
        }
        Ok(settings)
    }

    pub fn from_value(value: serde_json::Value) -> Result<Self, Box<dyn std::error::Error>> {
        let mut custom: Self = serde_json::from_value(value)?;

        for group in &mut custom.atlas_revealer.groups {
            if group.kind != crate::atlas_revealer::settings::GroupKind::Named {
                continue;
            }
            let targets = match group.name.as_str() {
                "Abyss" => "Abyssal Depths",
                "Quests" => {
                    for name in [
                        "The Matriarch Halls",
                        "The Patriarch Halls",
                        "Corrupted Nexus",
                        "Notable Location",
                    ] {
                        group.stock.remove(name);
                    }
                    crate::atlas_revealer::settings::QUEST_TARGETS
                }
                _ => continue,
            };
            for name in targets.split('|') {
                group.stock.entry(name.into()).or_insert(true);
            }
        }

        custom.seed_route_presets();
        if let Preset::Personal(index) = custom.route_presets.active
            && index >= custom.route_presets.personal.len()
        {
            return Err(custom
                .language
                .text("Личный пресет не найден.", "Personal preset not found.")
                .into());
        }
        let lang = custom.language;
        if crate::platform::parse_hotkey(&custom.settings_hotkey).is_none() {
            return Err(lang
                .text(
                    "Поддерживаются F1–F11 или буква/цифра с Ctrl, Alt или Shift.",
                    "Use F1–F11 or a letter or digit with Ctrl, Alt, or Shift.",
                )
                .into());
        }
        if custom.uniform_icon_size == 0 {
            return Err(lang
                .text(
                    "Общий размер иконок должен быть от 1 до 255.",
                    "Uniform icon size must be between 1 and 255.",
                )
                .into());
        }
        if !custom.atlas_revealer.valid() {
            return Err(lang
                .text("Некорректные настройки Атласа.", "Invalid Atlas settings.")
                .into());
        }
        let rewards = crate::atlas_revealer::ritual::reward_names();
        let filter = &mut custom.atlas_revealer.ritual_reward_filter;
        *filter = rewards
            .iter()
            .copied()
            .filter(|name| {
                filter
                    .iter()
                    .any(|value| value.trim().eq_ignore_ascii_case(name))
            })
            .map(str::to_owned)
            .collect();
        for name in rewards.into_iter().skip(1) {
            custom
                .atlas_revealer
                .ritual_weights
                .entry(name.into())
                .or_insert(0);
        }
        for map in [&custom.large, &custom.mini] {
            if !(0.01..=3.0).contains(&map.scale)
                || !(0.0..=4.0).contains(&map.icon_scale)
                || map.offset.iter().any(|offset| offset.abs() > 8192.0)
            {
                return Err(lang
                    .text(
                        "Некорректный масштаб или смещение карты.",
                        "Invalid map scale or offset.",
                    )
                    .into());
            }
        }
        Ok(custom)
    }

    pub fn style(&self, name: &str) -> Style {
        self.styles.get(name).copied().unwrap_or_default()
    }

    pub fn icon_size(&self, style: Style) -> u8 {
        if self.uniform_icons && style.size != 0 {
            self.uniform_icon_size
        } else {
            style.size
        }
    }

    pub fn atlas_path(&self, config: &Path) -> std::path::PathBuf {
        let path = config.with_file_name(&self.atlas);
        if path.is_file() || self.atlas != "radar-icons.png" {
            return path;
        }
        std::env::current_exe().map_or(path, |exe| exe.with_file_name("radar-icons.png"))
    }

    pub fn load_atlas(
        &self,
        config: &Path,
    ) -> Result<Option<crate::atlas::Atlas>, Box<dyn std::error::Error>> {
        if self.atlas.is_empty() {
            return Ok(None);
        }
        match crate::atlas::Atlas::read(&self.atlas_path(config)) {
            Err(_) if self.atlas == "radar-icons.png" => crate::atlas::Atlas::bundled().map(Some),
            result => result.map(Some),
        }
    }
}

fn merge(base: &mut serde_json::Value, incoming: serde_json::Value) {
    match (base, incoming) {
        (serde_json::Value::Object(base), serde_json::Value::Object(incoming)) => {
            for (key, value) in incoming {
                merge(base.entry(key).or_insert(serde_json::Value::Null), value);
            }
        }
        (base, incoming) => *base = incoming,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ritual_filter_normalizes_saved_labels_for_the_planner_and_picker() {
        let settings = Settings::from_profile(json!({
            "atlas_revealer": {
                "ritual_reward_filter": [" mageblood ", "[2 MODS]", "Mageblood", " "]
            }
        }))
        .unwrap();
        assert_eq!(
            settings.atlas_revealer.ritual_reward_filter,
            ["[2 mods]", "Mageblood"]
        );
    }

    #[test]
    fn previous_stock_ritual_scores_are_updated_and_custom_scores_are_preserved() {
        let defaults = crate::atlas_revealer::ritual::default_weights();
        let mut saved = defaults.clone();
        saved.insert("Omen of Dextral Erasure".into(), 2444);
        saved.insert("Omen of Dextral Crystallisation".into(), 199);
        saved.insert("Omen of Sinistral Crystallisation".into(), 3044);
        let load = |weights: &BTreeMap<String, i32>| {
            Settings::from_profile(json!({"atlas_revealer": {"ritual_weights": weights}}))
                .unwrap()
                .atlas_revealer
                .ritual_weights
        };
        assert_eq!(load(&saved), defaults);
        saved.insert("Mageblood".into(), 500);
        assert_eq!(load(&saved), saved);
    }

    #[test]
    fn older_profiles_get_a_disabled_atlas_without_changing_radar_defaults() {
        let settings = Settings::from_profile(json!({"hide_hubs": false})).unwrap();
        assert!(!settings.hide_hubs);
        assert!(!settings.atlas_revealer.enabled);
        assert!(!settings.atlas_revealer.only_selected_categories);
        assert_eq!(settings.atlas_revealer.groups.len(), 16);
        assert_eq!(settings.atlas_revealer.ritual_weights["Mageblood"], 197615);
    }

    #[test]
    fn retired_atlas_controls_load_without_being_written_back() {
        let profile = Settings::from_profile(json!({"atlas_revealer":{
        "show_fog_ships":true,"ship_size":45,"show_leylines":true,
        "leyline_color":[1,2,3,4],"leyline_thickness":5,"search":"Dunes",
        "show_hideout_rewards":true,"hideout_reward_filter":[],"hideout_rules":{"items":{}}
        }}))
        .unwrap();
        let atlas = json!(profile.atlas_revealer);
        assert_eq!(atlas["search"], "Dunes");
        assert!(atlas.get("show_fog_ships").is_none());
        assert!(atlas.get("hideout_rules").is_none());
    }
    #[test]
    fn legacy_hideout_group_is_removed_without_reordering_custom_groups() {
        let settings = Settings::default();
        let atlas = &settings.atlas_revealer;
        let mut groups = atlas.groups.clone();
        let mut custom = atlas.custom_group("My hideouts".into());
        custom.maps.push("PlayerAtlasHideout".into());
        custom.route = true;
        groups.insert(0, custom);
        let mut old_groups = json!(groups);
        old_groups
            .as_array_mut()
            .unwrap()
            .push(json!({"kind":"player_hideouts"}));
        let input = json!({"atlas_revealer": {"groups": old_groups}});
        let migrated = Settings::from_profile(input).unwrap().atlas_revealer.groups;
        assert_eq!(migrated, groups);
        let loaded =
            Settings::from_profile(json!({"atlas_revealer": {"groups": migrated}})).unwrap();
        assert_eq!(loaded.atlas_revealer.groups, migrated);
    }

    #[test]
    fn legacy_quest_category_gains_targets_and_preserves_existing_choices() {
        let mut groups = Settings::default().atlas_revealer.groups;
        let quests = groups
            .iter_mut()
            .find(|group| group.name == "Quests")
            .unwrap();
        quests.stock.clear();
        quests.stock.insert("The Withered Willow".into(), false);
        for name in [
            "The Matriarch Halls",
            "The Patriarch Halls",
            "Corrupted Nexus",
            "Notable Location",
        ] {
            quests.stock.insert(name.into(), true);
        }
        quests.route = true;
        let settings =
            Settings::from_profile(json!({"atlas_revealer": {"groups": groups}})).unwrap();
        let quests = settings
            .atlas_revealer
            .groups
            .iter()
            .find(|group| group.name == "Quests")
            .unwrap();
        assert!(quests.route);
        assert!(!quests.stock["The Withered Willow"]);
        assert!(quests.stock["Hilda's Campsite"]);
        assert!(quests.stock["Monastery of the Keepers"]);
        assert_eq!(quests.stock.len(), 17);
    }

    #[test]
    fn route_visibility_defaults_to_on_and_stays_off_across_presets() {
        assert!(Settings::from_profile(json!({})).unwrap().show_routes);
        let mut profile = Settings::from_profile(json!({ "show_routes": false })).unwrap();
        profile.apply_route_preset(Preset::Personal(0));
        let saved = serde_json::to_value(profile).unwrap();
        assert!(!Settings::from_profile(saved).unwrap().show_routes);
    }

    #[test]
    fn previous_default_route_interval_uses_the_faster_schedule() {
        let profile = Settings::from_profile(json!({ "routes": { "interval_ms": 250 } })).unwrap();
        assert_eq!(profile.routes.interval_ms, 80);
        assert_eq!(profile.routes.full_interval_ms, 3000);
    }

    #[test]
    fn legacy_route_profiles_ignore_arrows_and_keep_hidden_options() {
        let profile = Settings::from_profile(json!({
            "routes": {
                "straight": true, "hide_sockets_near": false, "socket_offset": [4, -3],
                "reached_distance": 75, "interval_ms": 125, "full_interval_ms": 2900,
                "reuse_segments": 6
            }
        }))
        .unwrap();
        let routes = serde_json::to_value(&profile.routes).unwrap();
        assert!(routes.get("straight").is_none());
        assert_eq!(routes["hide_sockets_near"], false);
        assert_eq!(routes["socket_offset"], json!([4, -3]));
        assert_eq!(routes["reached_distance"], 75);
        assert_eq!(routes["interval_ms"], 125);
        assert_eq!(routes["full_interval_ms"], 2900);
        assert_eq!(routes["reuse_segments"], 6);
    }

    #[test]
    fn expedition_is_opt_in_for_old_profiles_and_keeps_game_language() {
        let legacy = Settings::from_profile(json!({"language":"en"})).unwrap();
        assert!(!legacy.expedition.enabled);
        let profile = Settings::from_profile(json!({
            "expedition":{"enabled":true, "client":"ru","league":"standard"}
        }))
        .unwrap();
        assert!(profile.expedition.enabled && profile.expedition.scan);
        assert_eq!(profile.expedition.client, Some(Language::Ru));
        let loaded = Settings::from_profile(json!(profile)).unwrap();
        assert_eq!(profile.expedition, loaded.expedition);
    }

    #[test]
    fn fresh_install_uses_the_exported_profile() {
        let profile = Settings::from_source(Path::new("radar.json"), None).unwrap();
        let exported: serde_json::Value =
            serde_json::from_str(crate::resources::DEFAULT_PROFILE).unwrap();
        assert_eq!(profile.route_presets.active, Preset::Personal(0));
        let mut saved = serde_json::to_value(profile).unwrap();
        saved.as_object_mut().unwrap().remove("route_presets");
        assert_eq!(
            saved.as_object_mut().unwrap().remove("expedition"),
            Some(json!(crate::expedition::Settings::default()))
        );
        assert_eq!(
            saved.as_object_mut().unwrap().remove("atlas_revealer"),
            Some(json!(
                crate::atlas_revealer::settings::AtlasSettings::default()
            ))
        );
        assert_eq!(saved, exported);
    }

    #[test]
    fn partial_style_keeps_factory_sprite_and_path() {
        let mut settings = serde_json::to_value(Settings::default()).unwrap();
        merge(&mut settings, json!({"styles":{"ritual":{"size":24}}}));
        let settings: Settings = serde_json::from_value(settings).unwrap();
        let ritual = settings.style("ritual");
        assert_eq!(ritual.cell, Some([8, 40]));
        assert_eq!(ritual.size, 24);
        assert!(ritual.path);
    }

    #[test]
    fn old_profiles_drop_removed_visibility_flags_only() {
        let profile = Settings::from_profile(json!({
            "hide_background": false, "hide_paused": true, "hide_panels": true,
            "hide_hubs": false, "contour_color": [1,2,3], "label_background": true,
            "terrain_labels": false, "label_color": [0, 255, 0]
        }))
        .unwrap();
        let json = serde_json::to_value(profile).unwrap();
        assert_eq!(json["hide_hubs"], false);
        assert_eq!(json["settings_hotkey"], "F10");
        assert!(json.get("label_background").is_none());
        assert!(json.get("terrain_labels").is_none());
        assert!(json.get("label_color").is_none());
        assert!(json.get("contour_color").is_none());
        for removed in ["hide_background", "hide_paused", "hide_panels"] {
            assert!(json.get(removed).is_none());
        }
    }

    #[test]
    fn legacy_coop_preserves_explicit_auto_coop() {
        for (input, expected) in [
            (json!({"coop": true}), true),
            (json!({"coop": true, "auto_coop": false}), false),
            (json!({"coop": false, "auto_coop": true}), true),
        ] {
            assert_eq!(Settings::from_profile(input).unwrap().auto_coop, expected);
        }
    }

    #[test]
    fn uniform_size_leaves_zero_sizes_and_user_records_unchanged() {
        let mut profile = Settings::from_profile(json!({
            "coop": true, "uniform_icons": true, "uniform_icon_size": 32,
            "styles": {"waypoint": {"size": 19}, "boss": {"size": 0}},
            "landmarks": [{"area":"*", "tile":"x", "anchor":[0,0], "label":"Keep", "style":"waypoint"}],
            "rules": [{"prefix":"x", "style":"waypoint"}]
        })).unwrap();
        assert_eq!(profile.icon_size(profile.style("waypoint")), 32);
        assert_eq!(profile.icon_size(profile.style("boss")), 0);
        profile.uniform_icons = false;
        assert_eq!(profile.icon_size(profile.style("waypoint")), 19);
        let saved = serde_json::to_value(profile).unwrap();
        assert!(saved.get("coop").is_none());
        assert_eq!(saved["landmarks"][0]["label"], "Keep");
        assert_eq!(saved["rules"][0]["prefix"], "x");
    }
}
