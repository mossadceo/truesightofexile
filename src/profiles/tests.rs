use super::{ProfileWatch, Refresh, Store, save, watch::Reload};
use crate::settings::{Language, Settings};
use std::time::{Duration, Instant};

#[test]
fn preset_export_cannot_replace_the_radar_profile() {
    let directory = crate::test_dir();
    let profile = directory.join(format!(
        "TrueSightOfExile-Profile-{}.json",
        std::process::id()
    ));
    let export = directory.join(format!(
        "truesightofexile-profile-{}.json",
        std::process::id()
    ));
    assert!(super::export_preset(&export, &profile, b"{}", Language::En).is_err());
    for extension in ["hideouts.json", "hiveblood.json"] {
        assert!(
            super::export_preset(
                &profile.with_extension(extension),
                &profile,
                b"{}",
                Language::En
            )
            .is_err()
        );
    }
    assert!(!export.exists());
}

fn store(path: std::path::PathBuf, source: Option<Vec<u8>>) -> Store {
    Store::new(path, Settings::default(), source, None)
}

#[test]
fn automatic_reload_reaches_radar_and_ritual_changes_stay_local() {
    let path = crate::test_dir().join(format!("tsoe-refresh-{}.json", std::process::id()));
    let store = store(path.clone(), None);
    std::fs::write(&path, br#"{"auto_connect":false}"#).unwrap();
    store.reload(Reload::Automatic).unwrap();
    std::fs::remove_file(path).unwrap();
    assert!(
        !store
            .poll_settings(Instant::now())
            .unwrap()
            .settings
            .auto_connect
    );
    store.set_ritual_planner(&store.current(), true).unwrap();
    let (active, refresh) = store.take_reload().unwrap();
    let profile = active.settings;
    assert_eq!(refresh, Refresh::Full);
    assert!(profile.atlas_revealer.ritual_planner && !profile.auto_connect);
    assert!(
        store
            .poll_settings(Instant::now())
            .unwrap()
            .settings
            .atlas_revealer
            .ritual_planner
    );
    store.set_ritual_planner(&store.current(), false).unwrap();
    let (active, refresh) = store.take_reload().unwrap();
    let settings = active.settings;
    assert_eq!(refresh, Refresh::Ritual);
    assert!(!settings.atlas_revealer.ritual_planner);
}
#[test]
fn settings_save_replaces_profile_and_preserves_other_fields() {
    let path = crate::test_dir().join(format!(
        "truesightofexile-settings-test-{}.json",
        std::process::id()
    ));
    let mut profile = Settings::default();
    let source = save(&path, &profile, None).unwrap();
    profile.hide_hubs = false;
    save(&path, &profile, Some(&source)).unwrap();
    let updated = Settings::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert!(!updated.hide_hubs);
    assert_eq!(updated.style("ritual").cell, Some([8, 40]));
}

#[test]
fn legacy_profile_round_trips_edits_and_personal_routes_without_a_schema_upgrade() {
    let path = crate::test_dir().join(format!("legacy-rollback-{}.json", std::process::id()));
    let input = serde_json::json!({
        "language": "en", "auto_connect": false, "settings_hotkey": "Ctrl+Shift+K",
        "coop": true,
        "routes": {"straight": true, "interval_ms": 125, "socket_offset": [4, -3], "reuse_segments": 6},
        "rules": [{"prefix": "x", "style": "waypoint"}],
        "landmarks": [{"area": "*", "tile": "x", "anchor": [0, 0], "label": "Keep", "style": "waypoint"}],
        "atlas_revealer": {"enabled": true, "search": "Dunes", "ritual_reward_filter": ["Mageblood"]},
        "expedition": {"enabled": false, "client": "ru", "league": "standard"}
    });
    std::fs::write(&path, serde_json::to_vec(&input).unwrap()).unwrap();
    let store = Store::open(path.clone()).unwrap();
    let before = store.current();
    assert!(before.auto_coop && !before.auto_connect);
    assert_eq!(before.settings_hotkey, "Ctrl+Shift+K");
    assert_eq!(before.routes.interval_ms, 125);
    assert_eq!(before.routes.socket_offset, [4, -3]);
    assert_eq!(before.routes.reuse_segments, 6);
    assert_eq!(before.rules[0].prefix, "x");
    assert_eq!(before.landmarks[0].label, "Keep");
    assert_eq!(before.atlas_revealer.ritual_reward_filter, ["Mageblood"]);
    assert_eq!(before.expedition.client, Some(Language::Ru));
    let mut next = (*before).clone();
    next.uniform_icon_size = 27;
    next.large.offset = [12.5, -8.0];
    next.styles.get_mut("boss").unwrap().path = !before.style("boss").path;
    next.save_personal_route_preset("Сохранённый маршрут")
        .unwrap();
    let expected = store.publish(&before, next).unwrap().settings;
    assert!(store.flush().is_none());
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let actual = Store::open(path.clone()).unwrap().current();
    std::fs::remove_file(path).unwrap();
    assert!(saved.get("schema_version").is_none());
    assert_eq!(saved, serde_json::to_value(&*expected).unwrap());
    assert_eq!(saved, serde_json::to_value(&*actual).unwrap());
    assert_eq!(
        actual.export_route_preset().unwrap(),
        expected.export_route_preset().unwrap()
    );
}

fn wait_for_autosave(store: &Store) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while store
        .shared
        .lock()
        .unwrap()
        .save_job
        .as_ref()
        .is_some_and(|write| !write.job.is_finished())
    {
        assert!(Instant::now() < deadline, "autosave did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
    store.poll_settings(Instant::now());
}

#[test]
fn invalid_or_superseded_edits_never_reach_the_renderer_or_writer() {
    let profile = store(Default::default(), None);
    let base = profile.current();
    let mut invalid = (*base).clone();
    invalid.uniform_icon_size = 0;
    assert!(matches!(
        profile.publish(&base, invalid),
        Err(super::EditError::Invalid(_))
    ));
    assert_eq!(profile.revision(), 0);
    assert!(
        profile
            .poll_settings(Instant::now() + Duration::from_secs(3))
            .is_none()
    );
    assert!(profile.shared.lock().unwrap().save_job.is_none());

    profile
        .set_ritual_planner(&base, !base.atlas_revealer.ritual_planner)
        .unwrap();
    let current = profile.take_reload().unwrap().0;
    let mut late = (*base).clone();
    late.hide_hubs = !base.hide_hubs;
    assert!(matches!(
        profile.publish(&base, late),
        Err(super::EditError::Superseded)
    ));
    let applied = profile.poll_settings(Instant::now()).unwrap().settings;
    assert!(std::sync::Arc::ptr_eq(&applied, &current.settings));
    assert_eq!(applied.hide_hubs, base.hide_hubs);
    assert_ne!(
        applied.atlas_revealer.ritual_planner,
        base.atlas_revealer.ritual_planner
    );
}

#[test]
fn delayed_input_cannot_replace_a_profile_reloaded_from_disk() {
    let path = crate::test_dir().join(format!("tsoe-late-editor-{}.json", std::process::id()));
    let profile = store(path.clone(), None);
    let base = profile.current();
    std::fs::write(&path, br#"{"auto_connect":false,"uniform_icon_size":77}"#).unwrap();
    assert!(profile.reload(Reload::Automatic).unwrap());
    let active = profile.take_reload().unwrap().0;
    assert!(matches!(
        profile.publish(&base, (*base).clone()),
        Err(super::EditError::Superseded)
    ));
    assert_eq!(profile.current().uniform_icon_size, 77);
    assert!(std::sync::Arc::ptr_eq(&active.settings, &profile.current()));
    assert!(profile.flush().is_none());
    assert_eq!(Settings::read(&path).unwrap().uniform_icon_size, 77);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn stale_ritual_clear_and_close_cannot_modify_a_reloaded_profile() {
    let path = crate::test_dir().join(format!("tsoe-late-ritual-{}.json", std::process::id()));
    let profile = store(path.clone(), None);
    let shown = profile.current();
    let disk = br#"{"auto_connect":false,"atlas_revealer":{"ritual_planner":true,"ritual_reward_filter":["Mageblood"]}}"#;
    std::fs::write(&path, disk).unwrap();
    assert!(profile.reload(Reload::Automatic).unwrap());
    let updated = profile.current();
    assert!(matches!(
        profile.set_ritual_filter(&shown, vec![]),
        Err(super::EditError::Superseded)
    ));
    assert!(matches!(
        profile.set_ritual_planner(&shown, false),
        Err(super::EditError::Superseded)
    ));
    assert!(std::sync::Arc::ptr_eq(&updated, &profile.current()));
    assert!(updated.atlas_revealer.ritual_planner);
    assert_eq!(updated.atlas_revealer.ritual_reward_filter, ["Mageblood"]);
    assert_eq!(profile.take_reload().unwrap().1, Refresh::Full);
    assert_eq!(std::fs::read(&path).unwrap(), disk);
    let active = profile.set_ritual_filter(&updated, vec![]).unwrap();
    assert!(
        active
            .settings
            .atlas_revealer
            .ritual_reward_filter
            .is_empty()
    );
    assert_eq!(profile.take_reload().unwrap().1, Refresh::Ritual);
    assert!(profile.flush().is_none());
    assert!(
        Settings::read(&path)
            .unwrap()
            .atlas_revealer
            .ritual_reward_filter
            .is_empty()
    );
    std::fs::remove_file(path).unwrap();
}

#[test]
fn reload_requested_before_a_new_edit_cannot_replace_it() {
    let profile = store(Default::default(), None);
    let request = Reload::Requested(profile.revision());
    let before = profile.current();
    let mut next = (*before).clone();
    next.auto_connect = !before.auto_connect;
    profile.publish(&before, next).unwrap();
    assert!(profile.reload(request).is_err());
    assert_ne!(profile.current().auto_connect, before.auto_connect);
    assert!(profile.take_reload().is_none());
}

fn check_reload_and_recovery(name: &str, action: impl FnOnce(ProfileWatch, &Store)) {
    let path = crate::test_dir().join(format!("tsoe-{name}-{}.json", std::process::id()));
    let source = br#"{"language":"en","auto_connect":false,"uniform_icon_size":16}"#;
    std::fs::write(&path, source).unwrap();
    let profile = Store::open(path.clone()).unwrap();
    let original = profile.current();
    let mut next = (*original).clone();
    next.uniform_icon_size = 27;
    profile.publish(&original, next).unwrap();
    action(ProfileWatch::start(profile.clone()), &profile);
    assert!(profile.flush().is_none());
    assert_eq!(profile.current().uniform_icon_size, 16);
    assert_eq!(std::fs::read(&path).unwrap(), source);
    let status = profile.status();
    let recovery = std::path::Path::new(status.strip_prefix("Copy of unsaved changes: ").unwrap());
    assert_eq!(Settings::read(recovery).unwrap().uniform_icon_size, 27);
    std::fs::remove_file(recovery).unwrap();
    std::fs::remove_file(path).unwrap();
}

#[test]
fn tray_reload_before_an_overdue_save_keeps_both_versions() {
    check_reload_and_recovery("due-reload", |mut watch, profile| {
        // Time passed while the tray menu was held open. The next tick receives
        // the reload command and a due write at the same time.
        let now = Instant::now() + Duration::from_secs(2);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut update = watch.poll(now, true);
        loop {
            assert!(update.error.is_none(), "{:?}", update.error);
            assert!(profile.shared.lock().unwrap().save_job.is_none());
            if update
                .active
                .is_some_and(|active| active.settings.uniform_icon_size == 16)
            {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
            update = watch.poll(now, false);
        }
    });
}

#[test]
fn quitting_after_tray_reload_does_not_replace_the_requested_disk_copy() {
    check_reload_and_recovery("exit-reload", |mut watch, _| {
        watch.poll(Instant::now(), true);
    });
}

#[test]
fn automatic_reload_ignores_a_gap_while_an_editor_replaces_the_file() {
    let path = crate::test_dir().join(format!("tsoe-gap-{}.json", std::process::id()));
    std::fs::write(&path, br#"{"auto_connect":false}"#).unwrap();
    let profile = Store::open(path.clone()).unwrap();
    let original = profile.current();
    std::fs::remove_file(&path).unwrap();
    assert!(!profile.reload(Reload::Automatic).unwrap());
    assert!(std::sync::Arc::ptr_eq(&original, &profile.current()));
    assert!(!profile.current().auto_connect);
    std::fs::write(&path, br#"{"auto_connect":false,"uniform_icon_size":19}"#).unwrap();
    assert!(profile.reload(Reload::Automatic).unwrap());
    assert_eq!(profile.current().uniform_icon_size, 19);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn completed_autosave_keeps_edits_made_while_writing() {
    let store = store(Default::default(), None);
    store
        .publish(
            &store.current(),
            Settings {
                contour: false,
                ..Settings::default()
            },
        )
        .unwrap();
    let saved = {
        let state = store.shared.lock().unwrap();
        state.current.clone()
    };
    store
        .publish(
            &store.current(),
            Settings {
                contour: true,
                ..Settings::default()
            },
        )
        .unwrap();
    let mut state = store.shared.lock().unwrap();
    state
        .apply_save(&saved, Ok(b"first save".to_vec()))
        .unwrap();
    assert_eq!(state.source.as_deref(), Some(b"first save".as_slice()));
    assert!(state.current.contour && matches!(state.save, super::Save::After(_)));
}

#[test]
fn replacement_preserves_a_late_external_edit() {
    let dir = crate::test_dir();
    let profile = dir.join(format!("late-profile-{}.json", std::process::id()));
    let staged = profile.with_extension("tmp");
    let backup = staged.with_extension("backup.json");
    std::fs::write(&profile, b"external edit").unwrap();
    std::fs::write(&staged, b"editor changes").unwrap();

    let error = super::files::replace_checked(&profile, &staged, Some(b"expected"), Language::En)
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains(backup.file_name().unwrap().to_str().unwrap())
    );
    assert_eq!(std::fs::read(&profile).unwrap(), b"editor changes");
    assert_eq!(std::fs::read(&backup).unwrap(), b"external edit");
    std::fs::remove_file(profile).unwrap();
    std::fs::remove_file(backup).unwrap();
}

#[test]
fn failed_autosave_recovers_at_shutdown() {
    let folder = crate::test_dir().join(format!("truesightofexile-retry-{}", std::process::id()));
    let path = folder.join("radar.json");
    let store = store(path.clone(), None);
    store
        .publish(
            &store.current(),
            Settings {
                contour: false,
                ..Settings::default()
            },
        )
        .unwrap();
    store.poll_settings(Instant::now() + Duration::from_secs(1));
    wait_for_autosave(&store);
    assert!(store.status().contains("Ошибка сохранения"));
    std::fs::create_dir(&folder).unwrap();
    assert!(store.flush().is_none());
    let saved = Settings::read(&path).unwrap();
    if path.exists() {
        std::fs::remove_file(path).unwrap();
    }
    std::fs::remove_dir(folder).unwrap();
    assert!(!saved.contour);
}

#[test]
fn external_edit_is_preserved_and_reload_recovers_pending_settings() {
    let path = crate::test_dir().join(format!(
        "truesightofexile-conflict-{}.json",
        std::process::id()
    ));
    let source = save(&path, &Settings::default(), None).unwrap();
    let store = store(path.clone(), Some(source.clone()));
    store
        .publish(
            &store.current(),
            Settings {
                contour: false,
                ..Settings::default()
            },
        )
        .unwrap();
    let external = Settings {
        hide_hubs: false,
        ..Settings::default()
    };
    save(&path, &external, Some(&source)).unwrap();

    let applied = store.poll_settings(Instant::now() + Duration::from_secs(1));
    assert!(!applied.unwrap().settings.contour);
    wait_for_autosave(&store);
    assert!(Settings::read(&path).unwrap().contour);
    assert!(!Settings::read(&path).unwrap().hide_hubs);
    assert!(!store.reload(Reload::Automatic).unwrap());
    store.poll_settings(Instant::now() + Duration::from_secs(10));
    assert!(store.shared.lock().unwrap().save_job.is_none());
    let mut watch = ProfileWatch::start(store.clone());
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut update = watch.poll(Instant::now(), true);
    let reloaded = loop {
        assert!(update.error.is_none());
        if let Some(active) = update.active {
            break active;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
        update = watch.poll(Instant::now(), false);
    };
    drop(watch);
    assert!(store.poll_settings(Instant::now()).is_none());
    assert!(!reloaded.settings.hide_hubs);

    let status = store.status();
    let recovery = std::path::Path::new(
        status
            .strip_prefix("Копия несохранённых изменений: ")
            .unwrap(),
    );
    assert!(!Settings::read(recovery).unwrap().contour);
    std::fs::remove_file(recovery).unwrap();
    std::fs::remove_file(path).unwrap();
}

#[test]
fn settings_reach_radar_before_autosave() {
    let path = crate::test_dir().join(format!(
        "truesightofexile-live-gpui-{}.json",
        std::process::id()
    ));
    let store = store(path.clone(), None);
    let settings = Settings {
        contour: false,
        ..Settings::default()
    };
    store.publish(&store.current(), settings).unwrap();
    let now = Instant::now();
    let published = store.poll_settings(now);
    assert!(!published.unwrap().settings.contour);
    assert!(!path.exists());
    store.poll_settings(now + Duration::from_secs(1));
    wait_for_autosave(&store);
    assert!(!Settings::read(&path).unwrap().contour);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn editor_and_runtime_share_the_same_revision_and_shutdown_seals_it() {
    let path = crate::test_dir().join(format!("tsoe-final-profile-{}.json", std::process::id()));
    let store = Store::open(path.clone()).unwrap();
    let first = store.current();
    let mut next = (*first).clone();
    next.auto_connect = !first.auto_connect;
    store.publish(&first, next).unwrap();
    let applied = store.poll_settings(Instant::now()).unwrap().settings;
    assert!(std::sync::Arc::ptr_eq(&applied, &store.current()));
    assert_ne!(applied.auto_connect, first.auto_connect);
    assert!(store.flush().is_none());
    assert!(store.publish(&applied, (*first).clone()).is_err());
    assert_eq!(
        Settings::read(&path).unwrap().auto_connect,
        applied.auto_connect
    );
    std::fs::remove_file(path).unwrap();
}

#[test]
fn repeated_edits_during_a_conflict_recover_the_latest_version_on_exit() {
    let path = crate::test_dir().join(format!("tsoe-exit-conflict-{}.json", std::process::id()));
    let store = Store::open(path.clone()).unwrap();
    let mut local = Settings {
        language: Language::En,
        ..Settings::default()
    };
    store.publish(&store.current(), local.clone()).unwrap();
    std::fs::write(&path, br#"{"auto_connect":false}"#).unwrap();
    store.poll_settings(Instant::now() + Duration::from_secs(2));
    wait_for_autosave(&store);
    let status = store.status();
    assert!(status.contains("Save failed"));
    local.uniform_icon_size = 101;
    store.publish(&store.current(), local).unwrap();
    store.poll_settings(Instant::now() + Duration::from_secs(5));
    assert!(store.shared.lock().unwrap().save_job.is_none());
    assert_eq!(status, store.status());
    let message = store.flush().unwrap();
    let recovery = std::path::Path::new(message.split_once("Recovery copy: ").unwrap().1);
    assert_eq!(Settings::read(recovery).unwrap().uniform_icon_size, 101);
    assert_eq!(std::fs::read(&path).unwrap(), br#"{"auto_connect":false}"#);
    std::fs::remove_file(recovery).unwrap();
    std::fs::remove_file(path).unwrap();
}

#[test]
fn editor_and_radar_share_custom_icons_and_tray_reload_replaces_both_together() {
    let dir = crate::test_dir().join(format!("tsoe-sheet-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let config = dir.join("radar.json");
    let file = dir.join("user.png");
    let write_png = |color: [u8; 4]| {
        let mut encoder = png::Encoder::new(std::fs::File::create(&file).unwrap(), 64, 64);
        encoder.set_color(png::ColorType::Rgba);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&color.repeat(64 * 64))
            .unwrap();
    };
    let old = [12, 51, 100, 255];
    let new = [44, 28, 2, 123];
    write_png(old);
    std::fs::write(&config, br#"{"atlas":"user.png","auto_connect":false}"#).unwrap();
    let store = Store::open(config.clone()).unwrap();
    let first = store.active().icons.unwrap();
    assert_eq!(first.sample([0, 0], 0, 0), old);
    write_png(new);
    assert!(!store.reload(Reload::Automatic).unwrap());
    assert!(store.reload(Reload::Requested(store.revision())).unwrap());
    let gui = store.take_reload().unwrap().0.icons.unwrap();
    let radar = store.poll_settings(Instant::now()).unwrap().icons.unwrap();
    assert!(std::sync::Arc::ptr_eq(&gui, &radar));
    assert_eq!(radar.sample([0, 0], 0, 0), new);
    assert_eq!(first.sample([0, 0], 0, 0), old);
    std::fs::write(
        &config,
        br#"{"atlas":"user.png","language":"en","auto_connect":false}"#,
    )
    .unwrap();
    assert!(store.reload(Reload::Automatic).unwrap());
    assert!(std::sync::Arc::ptr_eq(&store.active().icons.unwrap(), &gui));
    std::fs::remove_file(file).unwrap();
    store.reload(Reload::Requested(store.revision())).unwrap();
    assert!(store.active().icons.is_none());
    std::fs::remove_file(config).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn malformed_or_newer_files_never_replace_the_last_usable_revision() {
    let path = crate::test_dir().join(format!("tsoe-schema-{}.json", std::process::id()));
    let store = store(path.clone(), None);
    let initial = store.current();
    for invalid in [
        r#"{"schema_version":3}"#,
        r#"{"unknown":{"future":true}}"#,
        "{",
    ] {
        std::fs::write(&path, invalid).unwrap();
        assert!(store.reload(Reload::Automatic).is_err());
        assert!(std::sync::Arc::ptr_eq(&initial, &store.current()));
        assert!(store.poll_settings(Instant::now()).is_none());
        assert!(store.take_reload().is_none());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), invalid);
    }
    std::fs::remove_file(path).unwrap();
}
