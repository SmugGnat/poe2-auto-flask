use std::sync::atomic::{AtomicU64, Ordering};

use super::*;

static NEXT_CASE: AtomicU64 = AtomicU64::new(0);
struct Temporary(PathBuf);
impl Temporary {
    fn new() -> Self {
        let id = NEXT_CASE.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("poe-profile-test-{}-{id}", std::process::id()));
        fs::create_dir(&root).expect("test directory");
        Self(root)
    }
    fn root(&self) -> PathBuf {
        self.0.clone()
    }
}
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn ui_settings_preserve_app_preferences_without_reloading_automation() {
    let temp = Temporary::new();
    let legacy = temp.0.join("missing.toml");
    let (mut editor, _) = ProfileStore::open(temp.root(), &legacy).unwrap();
    editor
        .save_automation_key(AutomationKey::parse("F8").unwrap())
        .unwrap();
    let (mut helper, _) = ProfileStore::open(temp.root(), &legacy).unwrap();
    assert_eq!(helper.settings().ui.scale_percent, None);
    let profile = helper.active_profile_id().to_owned();
    let key = editor.settings().automation_key;
    let geometry = WindowGeometry {
        x: Some(-387),
        y: Some(214),
        width: 1170,
        height: 828,
    };
    let mut settings = editor.settings().ui.clone();
    settings.scale_percent = Some(150);
    settings.window = Some(geometry);
    settings.skills.molten_shell_expanded = false;
    settings.skills.spirit_offering_expanded = false;
    settings.skills.immortal_call_expanded = false;
    editor.save_ui_settings(settings).unwrap();
    assert!(matches!(helper.check_for_reload(), ConfigReload::Unchanged));
    assert_eq!(helper.settings().ui.scale_percent, Some(150));
    assert_eq!(helper.settings().ui.window, Some(geometry));
    assert!(!helper.settings().ui.skills.molten_shell_expanded);
    assert!(!helper.settings().ui.skills.immortal_call_expanded);
    assert!(helper.settings().ui.skills.blood_rage_expanded);
    assert_eq!(helper.settings().automation_key, key);
    assert_eq!(helper.active_profile_id(), profile);

    let mut settings = editor.settings().ui.clone();
    settings.hide_to_tray_on_close = false;
    editor.save_ui_settings(settings).unwrap();
    let (again, _) = ProfileStore::open(temp.root(), &legacy).unwrap();
    assert_eq!(again.settings().ui.scale_percent, Some(150));
    assert_eq!(again.settings().ui.window, Some(geometry));
    assert_eq!(again.settings().ui.skills, editor.settings().ui.skills);
    assert!(!again.settings().ui.hide_to_tray_on_close);
    assert!(matches!(helper.check_for_reload(), ConfigReload::Unchanged));
}

#[test]
fn defaults_create_two_distinct_game_profiles() {
    let temp = Temporary::new();
    let (mut store, status) =
        ProfileStore::open(temp.root(), &temp.0.join("missing.toml")).unwrap();
    assert_eq!(status, ProfileStartup::Created);
    assert_eq!(store.active_profile_id(), POE2_DEFAULT);
    assert_eq!(store.current(), &Config::default());
    assert_eq!(store.list_profiles(Game::Poe1).unwrap().len(), 1);
    assert_eq!(store.list_profiles(Game::Poe2).unwrap().len(), 1);
    store.select_game(Game::Poe1).unwrap();
    assert_eq!(store.active_profile_id(), POE1_DEFAULT);
    let (again, status) = ProfileStore::open(temp.root(), &temp.0.join("missing.toml")).unwrap();
    assert_eq!(status, ProfileStartup::Loaded);
    assert_eq!(again.current(), &Config::default());
}

#[test]
fn poe2_profiles_save_and_reload_a_300_ms_skill_interval() {
    let temp = Temporary::new();
    let legacy = temp.0.join("missing.toml");
    let (mut store, _) = ProfileStore::open(temp.root(), &legacy).unwrap();
    let mut edit = store.profile_for_edit(Game::Poe2, POE2_DEFAULT).unwrap();
    let mut rule = crate::rules::Rule::new(1);
    assert_eq!(rule.branches[0].action.interval_ms, 1_000);
    rule.branches[0].action.skill = "MantraOfDestructionPlayer".into();
    rule.branches[0].action.interval_ms = 299;
    edit.config.custom_rules.rules.push(rule);
    assert!(store.save_edited(edit.clone()).is_err());

    edit.config.custom_rules.rules[0].branches[0]
        .action
        .interval_ms = 300;
    assert!(store
        .save_profile(Game::Poe1, POE1_DEFAULT, edit.config.clone())
        .is_err());
    store.save_edited(edit.clone()).unwrap();
    let (loaded, _) = ProfileStore::open(temp.root(), &legacy).unwrap();
    assert_eq!(loaded.current(), &edit.config);
}

#[test]
fn automation_key_reloads_across_profiles_and_reserves_its_base_key() {
    let temp = Temporary::new();
    let legacy = temp.0.join("missing.toml");
    let (mut editor, _) = ProfileStore::open(temp.root(), &legacy).unwrap();
    let (mut helper, _) = ProfileStore::open(temp.root(), &legacy).unwrap();
    assert_eq!(helper.settings().automation_key.label(), "F11");
    assert!(!fs::read_to_string(temp.0.join("settings.toml"))
        .unwrap()
        .contains("automation_key"));

    let enabled_key = AutomationKey::parse("f8").unwrap();
    editor.save_automation_key(enabled_key).unwrap();
    helper.check_for_reload();
    assert_eq!(helper.settings().automation_key, enabled_key);
    helper.select_game(Game::Poe1).unwrap();
    assert_eq!(helper.settings().automation_key, enabled_key);
    assert!(AutomationKey::parse("Ctrl+F8").is_err());

    let mut edit = editor.profile_for_edit(Game::Poe1, POE1_DEFAULT).unwrap();
    edit.config.poe1.skills.molten_shell.enabled = true;
    edit.config.poe1.skills.molten_shell.key = "Ctrl+F8".into();
    assert!(editor.save_edited(edit.clone()).is_err());
    edit.config.poe1.skills.molten_shell.key = "F11".into();
    editor.save_edited(edit).unwrap();
    assert!(editor
        .save_automation_key(AutomationKey::default())
        .is_err());
    assert_eq!(editor.settings().automation_key, enabled_key);
}

#[test]
fn migrates_legacy_without_modifying_or_deleting_original() {
    let temp = Temporary::new();
    let legacy = temp.0.join("config.toml");
    let source = concat!(
        "[general]\nenable_in_hideout = true\n",
        "[health]\nenabled = false\nthreshold_percent = 57.5\n",
        "[mana]\nenabled = true\nthreshold_percent = 42\n",
        "[poe1.utility]\ngranite = true\n",
        "[poe1.skills.spirit_offering]\nenabled = true\nkey = \"E\"\n",
    );
    fs::write(&legacy, source).unwrap();
    let (mut store, status) = ProfileStore::open(temp.root(), &legacy).unwrap();
    assert_eq!(status, ProfileStartup::Migrated);
    store.select_game(Game::Poe1).unwrap();
    assert!(store.current().general.enable_in_hideout);
    assert!(store.current().poe1.utility.granite);
    assert!(store.current().poe1.skills.spirit_offering.enabled);
    assert_eq!(store.current().health.threshold_percent, 57.5);
    store.select_game(Game::Poe2).unwrap();
    assert_eq!(store.current().poe1, Poe1Config::default());
    assert_eq!(store.current().mana.threshold_percent, 42.0);
    assert_eq!(store.current().health.random_threshold.min, 40.0);
    assert_eq!(store.current().mana.random_threshold.min, 20.0);
    assert_eq!(fs::read_to_string(&legacy).unwrap(), source);
}

#[test]
fn life_and_mana_expanded_settings_roundtrip_and_legacy_default() {
    let temp = Temporary::new();
    let (mut store, _) = ProfileStore::open(temp.root(), &temp.0.join("missing")).unwrap();
    let mut ui = store.settings().ui.clone();
    ui.life_expanded = true;
    store.save_ui_settings(ui).unwrap();
    let (store, _) = ProfileStore::open(temp.root(), &temp.0.join("missing")).unwrap();
    assert!(store.settings().ui.life_expanded);
    assert!(!store.settings().ui.mana_expanded);
}

#[test]
fn independent_profiles_duplicate_save_switch_and_hot_reload() {
    let temp = Temporary::new();
    let (mut store, _) = ProfileStore::open(temp.root(), &temp.0.join("missing")).unwrap();
    store.select_game(Game::Poe1).unwrap();
    let copied = store
        .create_profile(Game::Poe1, "Summoner / Maps", Some(POE1_DEFAULT))
        .unwrap();
    assert!(copied.id.starts_with("poe1-summoner-maps"));
    let mut edit = store.current().clone();
    edit.poe1.skills.spirit_offering.enabled = true;
    edit.poe1.utility.granite = true;
    store
        .save_profile(Game::Poe1, &copied.id, edit.clone())
        .unwrap();
    store.activate_profile(Game::Poe1, &copied.id).unwrap();
    assert_eq!(store.current(), &edit);
    assert_eq!(store.active_profile_id(), copied.id);
    store
        .rename_profile(Game::Poe1, &copied.id, "Mapping")
        .unwrap();
    assert_eq!(store.list_profiles(Game::Poe1).unwrap().len(), 2);
    let (mut second, _) = ProfileStore::open(temp.root(), &temp.0.join("missing")).unwrap();
    second.select_game(Game::Poe1).unwrap();
    assert_eq!(second.current(), &edit);
    store.activate_profile(Game::Poe1, POE1_DEFAULT).unwrap();
    assert!(matches!(
        second.check_for_reload(),
        ConfigReload::ProfileSwitched
    ));
    assert!(!second.current().poe1.skills.spirit_offering.enabled);
    store.delete_profile(Game::Poe1, &copied.id).unwrap();
    assert_eq!(store.list_profiles(Game::Poe1).unwrap().len(), 1);
}

#[test]
fn profile_order_persists_per_game_without_switching_the_active_profile() {
    let temp = Temporary::new();
    let legacy = temp.0.join("missing.toml");
    let (mut editor, _) = ProfileStore::open(temp.root(), &legacy).unwrap();
    let alpha = editor.create_profile(Game::Poe2, "Alpha", None).unwrap().id;
    let copy = editor
        .create_profile(Game::Poe2, "A Copy", Some(&alpha))
        .unwrap()
        .id;
    let poe1 = editor.create_profile(Game::Poe1, "A", None).unwrap().id;
    assert_eq!(
        editor.list_profile_ids(Game::Poe2).unwrap(),
        [POE2_DEFAULT, &alpha, &copy]
    );

    editor.activate_profile(Game::Poe2, &alpha).unwrap();
    let (mut helper, _) = ProfileStore::open(temp.root(), &legacy).unwrap();
    let original = helper.current().clone();
    editor.move_profile(Game::Poe2, &alpha, &copy).unwrap();
    editor
        .move_profile(Game::Poe2, &copy, POE2_DEFAULT)
        .unwrap();
    editor.rename_profile(Game::Poe2, &copy, "Zulu").unwrap();
    assert!(matches!(helper.check_for_reload(), ConfigReload::Unchanged));
    assert_eq!(helper.active_profile_id(), &alpha);
    assert_eq!(helper.current(), &original);

    let (reopened, _) = ProfileStore::open(temp.root(), &legacy).unwrap();
    assert_eq!(
        reopened.list_profile_ids(Game::Poe2).unwrap(),
        [&copy, POE2_DEFAULT, &alpha]
    );
    assert_eq!(
        reopened.list_profile_ids(Game::Poe1).unwrap(),
        [POE1_DEFAULT, &poe1]
    );
    assert_eq!(reopened.active_profile_id(), &alpha);
}

#[test]
fn profile_order_handles_legacy_settings_and_external_files() {
    let temp = Temporary::new();
    let legacy = temp.0.join("missing.toml");
    let (mut store, _) = ProfileStore::open(temp.root(), &legacy).unwrap();
    let import = |id, name| {
        let document = ProfileDocument::new(id, name, Game::Poe2, Config::default()).unwrap();
        let path = profile_path(&temp.0, id).unwrap();
        write_new(&path, &encode(&path, &document).unwrap()).unwrap();
    };
    import("poe2-extra", "Alpha");
    assert_eq!(
        store.list_profile_ids(Game::Poe2).unwrap(),
        ["poe2-extra", POE2_DEFAULT]
    );

    let (mut stale, _) = ProfileStore::open(temp.root(), &legacy).unwrap();
    store
        .rename_profile(Game::Poe2, "poe2-extra", "Zulu")
        .unwrap();
    import("poe2-imported", "Earliest");
    assert_eq!(
        store.list_profile_ids(Game::Poe2).unwrap(),
        ["poe2-extra", POE2_DEFAULT, "poe2-imported"]
    );
    assert!(stale
        .move_profile(Game::Poe2, "poe2-extra", POE2_DEFAULT)
        .is_err());
    assert!(store
        .move_profile(Game::Poe2, POE1_DEFAULT, POE2_DEFAULT)
        .is_err());
    assert!(store
        .move_profile(Game::Poe2, POE2_DEFAULT, "missing")
        .is_err());

    store.delete_profile(Game::Poe2, "poe2-extra").unwrap();
    assert_eq!(
        store.list_profile_ids(Game::Poe2).unwrap(),
        [POE2_DEFAULT, "poe2-imported"]
    );
    let recreated = store.create_profile(Game::Poe2, "Extra", None).unwrap();
    assert_eq!(recreated.id, "poe2-extra");
    assert_eq!(
        store.list_profile_ids(Game::Poe2).unwrap(),
        [POE2_DEFAULT, "poe2-imported", "poe2-extra"]
    );
    fs::remove_file(profile_path(&temp.0, "poe2-imported").unwrap()).unwrap();
    assert_eq!(
        store.list_profile_ids(Game::Poe2).unwrap(),
        [POE2_DEFAULT, "poe2-extra"]
    );
}

#[test]
fn in_process_editor_notifies_engine_and_detects_stale_snapshot() {
    let temp = Temporary::new();
    let (mut store, _) = ProfileStore::open(temp.root(), &temp.0.join("missing")).unwrap();
    store.select_game(Game::Poe1).unwrap();
    let stale = store.profile_for_edit(Game::Poe1, POE1_DEFAULT).unwrap();
    let mut changed = stale.clone();
    changed.config.health.threshold_percent = 47.0;
    store.save_edited(changed).unwrap();
    assert!(matches!(store.check_for_reload(), ConfigReload::Reloaded));
    assert_eq!(store.current().health.threshold_percent, 47.0);
    assert!(store.save_edited(stale).is_err());
    let added = store
        .create_profile(Game::Poe1, "Mapping", Some(POE1_DEFAULT))
        .unwrap();
    store.activate_profile(Game::Poe1, &added.id).unwrap();
    assert!(matches!(
        store.check_for_reload(),
        ConfigReload::ProfileSwitched
    ));
    assert!(matches!(store.check_for_reload(), ConfigReload::Unchanged));
}

#[test]
fn invalid_external_edits_fail_closed_and_recover() {
    let temp = Temporary::new();
    let (mut store, _) = ProfileStore::open(temp.root(), &temp.0.join("missing")).unwrap();
    store.select_game(Game::Poe1).unwrap();
    let original = store.current().clone();
    let path = profile_path(&temp.0, POE1_DEFAULT).unwrap();
    fs::write(&path, "[profile]\nname = \"broken\"\n").unwrap();
    assert!(matches!(store.check_for_reload(), ConfigReload::Invalid(_)));
    assert!(matches!(store.check_for_reload(), ConfigReload::Unchanged));
    assert_eq!(store.current(), &original);
    let valid =
        ProfileDocument::new(POE1_DEFAULT, "Default PoE1", Game::Poe1, original.clone()).unwrap();
    atomic_replace(&path, &encode(&path, &valid).unwrap()).unwrap();
    let mut changed = valid;
    changed.health.threshold_percent = 72.0;
    atomic_replace(&path, &encode(&path, &changed).unwrap()).unwrap();
    assert!(matches!(store.check_for_reload(), ConfigReload::Reloaded));
    assert_eq!(store.current().health.threshold_percent, 72.0);
    let settings = temp.0.join("settings.toml");
    fs::write(
        &settings,
        "schema_version = 999\nactive_poe1 = \"poe1-default\"\nactive_poe2 = \"poe2-default\"\n",
    )
    .unwrap();
    assert!(matches!(store.check_for_reload(), ConfigReload::Invalid(_)));
    assert_eq!(store.current().health.threshold_percent, 72.0);
}

#[test]
fn invalid_profiles_cannot_be_activated_or_saved() {
    let temp = Temporary::new();
    let (mut store, _) = ProfileStore::open(temp.root(), &temp.0.join("missing")).unwrap();
    assert!(store.activate_profile(Game::Poe1, "../outside").is_err());
    assert!(store.activate_profile(Game::Poe1, POE2_DEFAULT).is_err());
    assert!(store.delete_profile(Game::Poe2, POE2_DEFAULT).is_err());
    let id = store.create_profile(Game::Poe1, "One", None).unwrap().id;
    let mut invalid_config = Config::default();
    invalid_config.health.threshold_percent = 0.0;
    assert!(store.save_profile(Game::Poe1, &id, invalid_config).is_err());
    assert!(store
        .save_profile(Game::Poe2, &id, Config::default())
        .is_err());
    let mut wrong = Config::default();
    wrong.poe1.utility.granite = true;
    assert!(ProfileDocument::new("poe2-x", "x", Game::Poe2, wrong).is_err());
    assert!(valid_id("x\\y").is_err());
    assert!(valid_id("..").is_err());
    assert!(valid_name("   ").is_err());
}

#[test]
fn serializes_nearby_and_unique_flask_maps_without_losing_keys() {
    let mut config = Config::default();
    config.poe1.utility.granite = true;
    config.poe1.unique.writhing_jar = true;
    config.poe1.nearby.insert(
        crate::poe1::types::FlaskType::Granite,
        crate::poe1::config::NearbyRule::default(),
    );
    config.poe1.unique_conditions.insert(
        crate::poe1::types::UniqueFlask::WrithingJar,
        crate::poe1::config::UniqueConditions {
            nearby: Some(crate::poe1::config::NearbyRule::default()),
        },
    );
    let document = ProfileDocument::new("poe1-test", "Test", Game::Poe1, config.clone()).unwrap();
    let temp = Temporary::new();
    let path = temp.0.join("poe1-test.toml");
    fs::write(&path, encode(&path, &document).unwrap()).unwrap();
    let decoded = ProfileDocument::read(&path, "poe1-test", Some(Game::Poe1)).unwrap();
    assert_eq!(decoded.config(), config);
}
