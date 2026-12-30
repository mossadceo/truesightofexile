//! Only unversioned profiles need the historical defaults and key migrations.
//! Keep those profiles unversioned on write so older releases can reopen them.
use super::{Language, Preset, Settings};
use serde_json::Value;

impl Settings {
    pub(super) fn from_profile(mut input: Value) -> Result<Self, Box<dyn std::error::Error>> {
        let legacy = match input.get("schema_version") {
            None => true,
            Some(version) if version.as_u64() == Some(2) => false,
            Some(version) => {
                let language = match input.get("language").and_then(Value::as_str) {
                    Some("en") => Language::En,
                    _ => Language::Ru,
                };
                let message = language.text(
                    "Неподдерживаемая версия профиля",
                    "Unsupported profile version",
                );
                return Err(format!("{message} (schema_version = {version})").into());
            }
        };
        if legacy {
            migrate_legacy(&mut input);
        }
        let mut merged = serde_json::to_value(Self::default())?;
        merged.as_object_mut().unwrap().remove("route_presets");
        merged.as_object_mut().unwrap().remove("atlas_revealer");
        merge(&mut merged, input);
        let mut settings = Self::from_value(merged)?;

        if legacy {
            upgrade_legacy_groups(&mut settings);
            upgrade_ritual_weights(&mut settings);
        }
        for group in &mut settings.atlas_revealer.groups {
            if group.kind == crate::atlas_revealer::settings::GroupKind::Named
                && group.name == "Abyss"
                && let Some(&enabled) = group.stock.get("Abyssal Depths")
            {
                group
                    .stock
                    .entry("Abyssal Fissure".into())
                    .or_insert(enabled);
            }
        }
        match settings.route_presets.active {
            Preset::Personal(_) => settings.remember_route_preset(),
            preset => settings.apply_route_preset(preset),
        }
        Ok(settings)
    }
}
fn migrate_legacy(input: &mut Value) {
    if let Some(atlas) = input
        .get_mut("atlas_revealer")
        .and_then(Value::as_object_mut)
    {
        if let Some(groups) = atlas.get_mut("groups").and_then(Value::as_array_mut) {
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
    if let Some(routes) = input.get_mut("routes").and_then(Value::as_object_mut) {
        routes.remove("straight");
        if routes.get("interval_ms").and_then(Value::as_u64) == Some(250) {
            routes.remove("interval_ms");
        }
    }
    if let Some(object) = input.as_object_mut() {
        if let Some(Value::Bool(enabled)) = object.remove("coop") {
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
}

fn upgrade_legacy_groups(settings: &mut Settings) {
    for group in &mut settings.atlas_revealer.groups {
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
}

fn upgrade_ritual_weights(settings: &mut Settings) {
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
}

fn merge(base: &mut Value, incoming: Value) {
    match (base, incoming) {
        (Value::Object(base), Value::Object(incoming)) => {
            for (key, value) in incoming {
                merge(base.entry(key).or_insert(Value::Null), value);
            }
        }
        (base, incoming) => *base = incoming,
    }
}
