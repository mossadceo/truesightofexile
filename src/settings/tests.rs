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
    let loaded = Settings::from_profile(json!({"atlas_revealer": {"groups": migrated}})).unwrap();
    assert_eq!(loaded.atlas_revealer.groups, migrated);
}

#[test]
fn abyssal_fissure_inherits_depths_only_when_the_profile_has_no_choice() {
    let mut abyss = Settings::default()
        .atlas_revealer
        .groups
        .into_iter()
        .find(|group| group.name == "Abyss")
        .unwrap();
    for enabled in [false, true] {
        abyss.stock.insert("Abyssal Depths".into(), enabled);
        abyss.stock.remove("Abyssal Fissure");
        let mut input = json!({"atlas_revealer": {"groups": [abyss]}});
        for version in [None, Some(2)] {
            if let Some(version) = version {
                input["schema_version"] = json!(version);
            }
            let mut profile = Settings::from_profile(input.clone()).unwrap();
            let stock = &mut profile.atlas_revealer.groups[0].stock;
            assert_eq!(stock["Abyssal Fissure"], enabled);
            stock.insert("Abyssal Fissure".into(), !enabled);
            let saved = Settings::from_profile(json!(profile)).unwrap();
            assert_eq!(
                saved.atlas_revealer.groups[0].stock["Abyssal Fissure"],
                !enabled
            );
        }
    }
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
    let settings = Settings::from_profile(json!({"atlas_revealer": {"groups": groups}})).unwrap();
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
fn tracker_is_enabled_for_older_profiles_and_remembers_each_switch() {
    for mut input in [json!({}), json!({"schema_version": 2})] {
        let settings = Settings::from_profile(input.clone()).unwrap();
        assert!(settings.tracker.hiveblood && settings.tracker.gold);
        input["tracker"] = json!({"hiveblood": false});
        let mut settings = Settings::from_profile(input).unwrap();
        assert!(!settings.tracker.hiveblood && settings.tracker.gold);
        settings.tracker.hiveblood = true;
        settings.tracker.gold = false;
        let loaded = Settings::from_profile(json!(settings)).unwrap();
        assert_eq!(loaded.tracker, settings.tracker);
    }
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
        saved.as_object_mut().unwrap().remove("tracker"),
        Some(json!(TrackerSettings::default()))
    );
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
    let settings = Settings::from_profile(json!({"styles":{"ritual":{"size":24}}})).unwrap();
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
    }))
    .unwrap();
    assert_eq!(profile.icon_size(profile.style("waypoint")), 32);
    assert_eq!(profile.icon_size(profile.style("boss")), 0);
    profile.uniform_icons = false;
    assert_eq!(profile.icon_size(profile.style("waypoint")), 19);
    let saved = serde_json::to_value(profile).unwrap();
    assert!(saved.get("coop").is_none());
    assert_eq!(saved["landmarks"][0]["label"], "Keep");
    assert_eq!(saved["rules"][0]["prefix"], "x");
}

#[test]
fn profiles_keep_their_schema_and_unknown_versions_fail_closed() {
    let legacy = Settings::from_profile(json!({"routes":{"interval_ms":250}})).unwrap();
    assert_eq!(legacy.routes.interval_ms, 80);
    assert!(json!(legacy).get("schema_version").is_none());
    let versioned =
        Settings::from_profile(json!({"schema_version":2,"routes":{"interval_ms":250}})).unwrap();
    let saved = json!(versioned);
    assert_eq!(saved["schema_version"], 2);
    assert_eq!(
        Settings::from_profile(saved).unwrap().routes.interval_ms,
        250
    );
    for value in [json!(0), json!(3), json!("2"), serde_json::Value::Null] {
        assert!(Settings::from_profile(json!({"schema_version":value})).is_err());
    }
    for (language, message) in [
        ("en", "Unsupported profile version"),
        ("ru", "Неподдерживаемая версия профиля"),
    ] {
        let error =
            Settings::from_profile(json!({"language":language,"schema_version":3})).unwrap_err();
        assert_eq!(error.to_string(), format!("{message} (schema_version = 3)"));
    }
}

#[test]
fn versioned_profiles_keep_explicit_weights_that_match_legacy_defaults() {
    let mut weights = crate::atlas_revealer::ritual::default_weights();
    weights.insert("Omen of Dextral Erasure".into(), 2444);
    weights.insert("Omen of Dextral Crystallisation".into(), 199);
    weights.insert("Omen of Sinistral Crystallisation".into(), 3044);
    let profile = Settings::from_profile(
        json!({"schema_version":2,"atlas_revealer":{"ritual_weights":weights}}),
    )
    .unwrap();
    assert_eq!(profile.atlas_revealer.ritual_weights, weights);
}
