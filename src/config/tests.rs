use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::game::Game;
use crate::poe1::types::FlaskType;

use super::{Config, ConfigManager, ConfigStartup, DEFAULT_CONFIG_TEXT};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

#[test]
fn writhing_jar_toggle_and_optional_nearby_parse_independently() {
    use super::Config;
    use crate::poe1::types::UniqueFlask;
    use std::path::Path;

    let enabled = Config::parse(
        Path::new("test.toml"),
        "[poe1.unique]\nwrithing_jar = true\n",
    )
    .unwrap();
    assert!(enabled.poe1.unique.writhing_jar);
    assert!(enabled.poe1.unique_conditions.is_empty());

    let gated = Config::parse(
        Path::new("test.toml"),
        concat!(
            "[poe1.unique]\nwrithing_jar = true\n",
            "[poe1.unique_conditions.writhing_jar.nearby]\n",
            "enabled = true\nradius = 60\nminimum_count = 1\nminimum_rarity = \"normal\"\n"
        ),
    )
    .unwrap();
    assert!(gated.poe1.unique.writhing_jar);
    assert!(
        gated
            .poe1
            .unique_conditions
            .get(&UniqueFlask::WrithingJar)
            .unwrap()
            .nearby
            .unwrap()
            .enabled
    );
    assert!(Config::parse(
        Path::new("test.toml"),
        "[poe1.unique_conditions.writhing_jar.nearby]\nradius = 151\n"
    )
    .is_err());
    assert!(Config::parse(
        Path::new("test.toml"),
        "[poe1.unique]\nunknown_unique = true\n"
    )
    .is_err());
}

#[test]
fn spirit_offering_configuration_is_opt_in_and_validated() {
    let defaults = Config::default();
    assert!(!defaults.poe1.skills.spirit_offering.enabled);
    let configured = Config::parse(
            Path::new("test.toml"),
            "[poe1.skills.spirit_offering]\nenabled = true\nkey = \"E\"\nnearby_radius = 50\nnearby_minimum_count = 2\n",
        )
        .unwrap();
    assert!(configured.poe1.skills.spirit_offering.enabled);
    assert_eq!(configured.poe1.skills.spirit_offering.nearby_radius, 50);
    assert_eq!(
        configured.poe1.skills.spirit_offering.nearby_minimum_count,
        2
    );
    for bad in [
        "nearby_radius = 0",
        "nearby_radius = 151",
        "nearby_minimum_count = 0",
        "nearby_minimum_count = 513",
    ] {
        let input = format!("[poe1.skills.spirit_offering]\n{bad}\n");
        assert!(
            Config::parse(Path::new("test.toml"), &input).is_err(),
            "{bad}"
        );
    }
    assert!(Config::parse(
            Path::new("test.toml"),
            "[poe1.skills.blood_rage]\nenabled = true\nkey = \"T\"\n[poe1.skills.spirit_offering]\nenabled = true\nkey = \"T\"\n",
        )
        .is_err());
}

#[test]
fn new_skill_presets_default_off_and_validate_their_settings() {
    let defaults = Config::default();
    assert!(!defaults.poe1.skills.steelskin.enabled);
    assert!(!defaults.poe1.skills.bladefall_of_trarthus.enabled);
    assert!(!defaults.poe1.skills.convocation.enabled);
    assert!(!defaults.poe1.skills.immortal_call.enabled);
    let source = "[poe1.skills.steelskin]\nenabled = true\nkey = \"Ctrl+R\"\nthreshold_percent = 65\n[poe1.skills.bladefall_of_trarthus]\nenabled = true\nkey = \"Alt+F\"\n";
    let config = Config::parse(Path::new("test.toml"), source).unwrap();
    assert_eq!(config.poe1.skills.steelskin.threshold_percent, 65);
    assert_eq!(
        config.poe1.skills.steelskin.binding().unwrap().label(),
        "Ctrl+R"
    );
    assert_eq!(
        config
            .poe1
            .skills
            .bladefall_of_trarthus
            .binding()
            .unwrap()
            .label(),
        "Alt+F"
    );
    for percent in [0, 100, 255] {
        let source = format!("[poe1.skills.steelskin]\nthreshold_percent = {percent}\n");
        assert!(Config::parse(Path::new("test.toml"), &source).is_err());
    }
    let convocation = Config::parse(
        Path::new("test.toml"),
        "[poe1.skills.convocation]\nenabled = true\nkey = \"Alt+W\"\n",
    )
    .unwrap();
    assert_eq!(
        convocation
            .poe1
            .skills
            .convocation
            .binding()
            .unwrap()
            .label(),
        "Alt+W"
    );
    for skill in [
        "steelskin",
        "bladefall_of_trarthus",
        "convocation",
        "immortal_call",
    ] {
        let source = format!("[poe1.skills.{skill}]\nkey = \"Ctrl+Shift+R\"\n");
        assert!(Config::parse(Path::new("test.toml"), &source).is_err());
    }
}

#[test]
fn guard_shield_conditions_are_optional_bounded_and_round_trip() {
    for skill in ["molten_shell", "steelskin", "immortal_call"] {
        let parse = |settings: &str| {
            Config::parse(
                Path::new("test.toml"),
                &format!("[poe1.skills.{skill}]\n{settings}\n"),
            )
        };
        let old = parse("enabled = true\nthreshold_percent = 80").unwrap();
        assert_eq!(old.poe1.skills.molten_shell.shield_threshold_percent, 0);
        assert_eq!(old.poe1.skills.steelskin.shield_threshold_percent, 0);
        assert_eq!(old.poe1.skills.immortal_call.shield_threshold_percent, 0);
        for percent in [0, 1, 95, 99] {
            let config = parse(&format!("shield_threshold_percent = {percent}")).unwrap();
            let value = match skill {
                "molten_shell" => config.poe1.skills.molten_shell.shield_threshold_percent,
                "steelskin" => config.poe1.skills.steelskin.shield_threshold_percent,
                _ => config.poe1.skills.immortal_call.shield_threshold_percent,
            };
            assert_eq!(value, percent);
            let saved = toml::to_string(&config).unwrap();
            assert_eq!(
                Config::parse(Path::new("test.toml"), &saved).unwrap(),
                config
            );
        }
        for value in ["-1", "100", "255", "256", "95.5", "\"95\""] {
            assert!(
                parse(&format!("shield_threshold_percent = {value}")).is_err(),
                "{skill}: {value}"
            );
        }
        for value in [0, 100] {
            assert!(parse(&format!("threshold_percent = {value}")).is_err());
        }
    }
    let mut config = Config::default();
    config.poe1.skills.molten_shell.enabled = true;
    config.poe1.skills.molten_shell.threshold_percent = 80;
    config.poe1.skills.molten_shell.shield_threshold_percent = 95;
    assert!(config
        .poe1_summary()
        .contains("Molten Shell [Q, Life <=80% OR Shield <=95%]"));
    config.poe1.skills.immortal_call.enabled = true;
    config.poe1.skills.immortal_call.threshold_percent = 85;
    config.poe1.skills.immortal_call.shield_threshold_percent = 90;
    assert!(config
        .poe1_summary()
        .contains("Immortal Call [D, Life <=85% OR Shield <=90%]"));
}

#[test]
fn focus_supports_life_or_shield_only_and_validates_the_enabled_rule() {
    let parse = |settings: &str| {
        Config::parse(
            Path::new("test.toml"),
            &format!("[poe1.skills.focus]\n{settings}"),
        )
    };
    assert!(!Config::default().poe1.skills.focus.enabled);
    let life = parse("enabled = true\nthreshold_percent = 80").unwrap();
    assert_eq!(life.poe1.skills.focus.shield_threshold_percent, 0);
    let shield = parse(
        "enabled = true\nthreshold_percent = 0\nshield_threshold_percent = 80\nkey = \"Ctrl+G\"",
    )
    .unwrap();
    assert!(shield
        .poe1_summary()
        .contains("Focus [Ctrl+G, Shield <=80%]"));
    assert_eq!(
        Config::parse(Path::new("test.toml"), &toml::to_string(&shield).unwrap()).unwrap(),
        shield
    );
    assert!(parse("enabled = true\nthreshold_percent = 0\nshield_threshold_percent = 0").is_err());
    assert!(parse("threshold_percent = 100").is_err());
    assert!(parse("shield_threshold_percent = 100").is_err());
}

#[test]
fn new_skills_share_existing_key_conflict_validation() {
    let path = Path::new("test.toml");
    for added in [
        "steelskin",
        "bladefall_of_trarthus",
        "convocation",
        "immortal_call",
        "focus",
    ] {
        for other in [
            "molten_shell",
            "blood_rage",
            "spirit_offering",
            "steelskin",
            "bladefall_of_trarthus",
            "convocation",
            "immortal_call",
            "focus",
        ] {
            if added == other {
                continue;
            }
            let source = format!("[poe1.skills.{added}]\nenabled = true\nkey = \"Ctrl+Q\"\n[poe1.skills.{other}]\nenabled = true\nkey = \"Ctrl+Q\"\n");
            assert!(Config::parse(path, &source).is_err(), "{added}/{other}");
        }
        let source = format!("[poe1.skills.{added}]\nenabled = true\nkey = \"Ctrl+F8\"\n");
        let config = Config::parse(path, &source).unwrap();
        assert!(config
            .poe1
            .skills
            .validate_toggle_key(crate::input::AutomationKey::parse("F8").unwrap())
            .is_err());
    }
}

#[test]
fn bundled_default_config_matches_built_in_defaults() {
    let config = Config::parse(Path::new("config.toml"), DEFAULT_CONFIG_TEXT)
        .expect("bundled default config must parse");
    assert_eq!(config, Config::default());
}

#[test]
fn missing_config_is_created_with_defaults() {
    let (dir, path) = temp_config_path();
    let manager = ConfigManager::load(path.clone()).expect("config manager should load");

    assert_eq!(manager.startup(), &ConfigStartup::Created);
    assert!(manager.current_from_file());
    assert_eq!(manager.current(), &Config::default());
    assert_eq!(
        fs::read_to_string(&path).expect("created config should be readable"),
        DEFAULT_CONFIG_TEXT
    );

    fs::remove_dir_all(dir).expect("temporary directory should be removable");
}

#[test]
fn existing_config_is_loaded_without_overwrite() {
    let (dir, path) = temp_config_path();
    let text = r#"
[general]
enable_in_hideout = true

[health]
enabled = true
threshold_percent = 55.0

[mana]
enabled = false
threshold_percent = 25.0
"#;
    fs::write(&path, text).expect("test config should be writable");

    let manager = ConfigManager::load(path.clone()).expect("config manager should load");
    assert_eq!(manager.startup(), &ConfigStartup::Loaded);
    assert!(manager.current_from_file());
    assert!(manager.current().general.enable_in_hideout);
    assert_eq!(manager.current().health.threshold_percent, 55.0);
    assert!(!manager.current().mana.enabled);
    assert_eq!(
        fs::read_to_string(&path).expect("existing config should remain readable"),
        text
    );

    fs::remove_dir_all(dir).expect("temporary directory should be removable");
}

#[test]
fn legacy_poll_and_key_fields_are_ignored() {
    let text = r#"
[general]
poll_interval_ms = 50
enable_in_hideout = true

[health]
enabled = true
threshold_percent = 55.0
key = "Q"

[mana]
enabled = true
threshold_percent = 25.0
key = "2"
"#;

    let config = Config::parse(Path::new("config.toml"), text).expect("valid config");
    assert!(config.general.enable_in_hideout);
    assert_eq!(config.health.threshold_percent, 55.0);
    assert_eq!(config.mana.threshold_percent, 25.0);
    assert_eq!(config.health.random_threshold.min, 40.0);
    assert_eq!(config.mana.random_threshold.min, 20.0);
    assert_eq!(config.health.reaction_delay.max_ms, 300);
}

#[test]
fn recovery_ranges_roundtrip_and_validate() {
    let mut config = Config::default();
    config.health.random_threshold = crate::config::PercentRange {
        enabled: true,
        min: 42.5,
        max: 59.5,
    };
    config.health.reaction_delay = crate::config::TimeRange {
        enabled: true,
        min_ms: 0,
        max_ms: 10_000,
    };
    config.health.repeat_interval = crate::config::TimeRange {
        enabled: true,
        min_ms: 100,
        max_ms: 300_000,
    };
    config.health.critical_enabled = true;
    config.health.critical_percent = 1.5;
    let text = toml::to_string(&config).unwrap();
    assert_eq!(
        Config::parse(Path::new("config.toml"), &text).unwrap(),
        config
    );
    config.mana.repeat_interval.min_ms = 99;
    assert!(config
        .validate(Game::Poe2)
        .unwrap_err()
        .to_string()
        .contains("mana.repeat_interval"));
    config.mana.repeat_interval.min_ms = 100;
    config.health.random_threshold.min = f32::NAN;
    assert!(config
        .validate(Game::Poe2)
        .unwrap_err()
        .to_string()
        .contains("random_threshold"));
}

#[test]
fn ranges_preserve_explicit_mana_values_and_reject_bad_limits() {
    let mut c = Config::default();
    c.mana.random_threshold = c.health.random_threshold;
    c.mana.random_threshold.enabled = true;
    c.mana.repeat_interval.enabled = true;
    c.mana.repeat_interval.min_ms = 100;
    let text = toml::to_string(&c).unwrap();
    assert_eq!(Config::parse(Path::new("config.toml"), &text).unwrap(), c);
    for game in [Game::Poe1, Game::Poe2] {
        c.validate(game).unwrap();
        let mut bad = c.clone();
        bad.mana.random_threshold.min = 61.0;
        assert!(bad.validate(game).is_err());
        let mut bad = c.clone();
        bad.mana.repeat_interval.max_ms = 300_001;
        assert!(bad.validate(game).is_err());
        let mut bad = c.clone();
        bad.health.reaction_delay.max_ms = 10_001;
        assert!(bad.validate(game).is_err());
        let mut bad = c.clone();
        bad.mana.critical_enabled = true;
        assert!(bad.validate(game).is_err());
    }
}

#[test]
fn poe1_utility_is_opt_in_and_keeps_old_config_compatible() {
    let config = Config::parse(
        Path::new("config.toml"),
        "[poe1.utility]\nquicksilver=true\n",
    )
    .unwrap();
    assert!(config.poe1.utility.quicksilver);
    assert!(!config.poe1.utility.granite);
    assert!(!Config::default().poe1.utility.quicksilver);
}

#[test]
fn poe1_all_utility_types_are_independently_configurable() {
    let text = "[poe1.utility]\njade = true\nsilver = true\n";
    let parsed = Config::parse(Path::new("test.toml"), text).unwrap();
    assert!(parsed.poe1.utility.enabled(FlaskType::Jade));
    assert!(parsed.poe1.utility.enabled(FlaskType::Silver));
    assert!(!parsed.poe1.utility.enabled(FlaskType::Quicksilver));
    for kind in crate::poe1::types::UTILITY_TYPES {
        let key = kind.name().to_ascii_lowercase();
        let cfg = Config::parse(
            Path::new("test.toml"),
            &format!("[poe1.utility]\n{key} = true\n"),
        )
        .unwrap();
        assert!(cfg.poe1.utility.enabled(kind), "{key}");
    }
}

#[test]
fn quicksilver_movement_gate_defaults_off_and_checks_range() {
    assert_eq!(Config::default().poe1.quicksilver_min_run_ms, 0);
    let cfg = Config::parse(
        Path::new("test.toml"),
        "[poe1]\nquicksilver_min_run_ms = 750\n",
    )
    .unwrap();
    assert_eq!(cfg.poe1.quicksilver_min_run_ms, 750);
    assert!(Config::parse(
        Path::new("test.toml"),
        "[poe1]\nquicksilver_min_run_ms = 50\n"
    )
    .is_err());
    assert!(Config::parse(
        Path::new("test.toml"),
        "[poe1]\nquicksilver_min_run_ms = 5001\n"
    )
    .is_err());
}

#[test]
fn nearby_rules_are_opt_in_and_accept_at_least_rarity() {
    let default = Config::default();
    assert!(default.poe1.nearby.is_empty());
    let cfg = Config::parse(
        Path::new("test.toml"),
        r#"
[poe1.utility]
granite = true
[poe1.nearby.granite]
minimum_rarity = "rare"
minimum_count = 1
radius = 60
"#,
    )
    .unwrap();
    assert!(cfg.poe1.utility.granite);
    let rule = cfg.poe1.nearby.get(&FlaskType::Granite).unwrap();
    assert!(rule.enabled);
    assert_eq!(
        rule.minimum_rarity,
        crate::poe1::config::MinimumRarity::Rare
    );
    assert_eq!(rule.minimum_rarity.first_index(), 2);
    assert_eq!(rule.minimum_count, 1);
    assert_eq!(rule.radius, 60);
}

#[test]
fn invalid_nearby_rules_are_rejected() {
    for body in [
        "radius = 0",
        "radius = 151",
        "minimum_count = 0",
        "minimum_count = 513",
        r#"minimum_rarity = "boss""#,
    ] {
        let cfg = format!("[poe1.nearby.granite]\n{body}\n");
        assert!(
            Config::parse(Path::new("test.toml"), &cfg).is_err(),
            "{body}"
        );
    }
    assert!(Config::parse(Path::new("test.toml"), "[poe1.nearby.life]\nradius = 60\n").is_err());
}

#[test]
fn molten_shell_is_opt_in_and_validated() {
    let default = Config::default();
    assert!(!default.poe1.skills.molten_shell.enabled);
    let parsed = Config::parse(
        Path::new("config.toml"),
        "[poe1.skills.molten_shell]\nenabled = true\nthreshold_percent = 95\nkey = \"Q\"\n",
    )
    .expect("valid Molten Shell config");
    assert!(parsed.poe1.skills.molten_shell.enabled);
    assert_eq!(
        parsed.poe1.skills.molten_shell.binding().unwrap().vk,
        u16::from(b'Q')
    );
    for (key, expected) in [
        ("ctrl + q", "Ctrl+Q"),
        ("Shift+B", "Shift+B"),
        ("Alt+F12", "Alt+F12"),
    ] {
        let text = format!("[poe1.skills.molten_shell]\nenabled = true\nkey = \"{key}\"\n");
        let parsed = Config::parse(Path::new("test.toml"), &text).unwrap();
        assert_eq!(
            parsed.poe1.skills.molten_shell.binding().unwrap().label(),
            expected
        );
    }
    for key in [
        "F11",
        "Ctrl+F11",
        "Ctrl+Alt+Q",
        "Super+Q",
        "Mouse1",
        "F13",
        "",
    ] {
        let text = format!("[poe1.skills.molten_shell]\nenabled = true\nkey = \"{key}\"\n");
        assert!(
            Config::parse(Path::new("config.toml"), &text).is_err(),
            "{key}"
        );
    }
    for percent in [0, 100] {
        let text = format!("[poe1.skills.molten_shell]\nthreshold_percent = {percent}\n");
        assert!(Config::parse(Path::new("config.toml"), &text).is_err());
    }
}

#[test]
fn blood_rage_config_is_opt_in_and_bounds_checked() {
    let defaults = Config::default();
    assert!(!defaults.poe1.skills.blood_rage.enabled);
    assert!(defaults.poe1.skills.blood_rage.require_nearby_monsters);
    let parsed = Config::parse(
        Path::new("test.toml"),
        "[poe1.skills.blood_rage]\nenabled = true\nkey = \"T\"\nmin_life_percent = 80\n",
    )
    .unwrap();
    assert!(parsed.poe1.skills.blood_rage.enabled);
    assert_eq!(
        parsed.poe1.skills.blood_rage.binding().unwrap().vk,
        u16::from(b'T')
    );
    for invalid in [
        "key = \"Mouse1\"",
        "min_life_percent = 0",
        "min_life_percent = 101",
        "nearby_radius = 0",
        "nearby_radius = 151",
        "nearby_minimum_count = 0",
        "nearby_minimum_count = 513",
    ] {
        let config = format!("[poe1.skills.blood_rage]\n{invalid}\n");
        assert!(
            Config::parse(Path::new("test.toml"), &config).is_err(),
            "{invalid}"
        );
    }
    let duplicate = "[poe1.skills.molten_shell]\nenabled = true\nkey = \"R\"\n[poe1.skills.blood_rage]\nenabled = true\nkey = \"R\"\n";
    let distinct = "[poe1.skills.molten_shell]\nenabled = true\nkey = \"R\"\n[poe1.skills.blood_rage]\nenabled = true\nkey = \"T\"\n";
    assert!(Config::parse(Path::new("test.toml"), duplicate).is_err());
    assert!(Config::parse(Path::new("test.toml"), distinct).is_ok());
}

#[test]
fn invalid_threshold_is_rejected() {
    let text = r#"
[health]
threshold_percent = 0.0
"#;

    assert!(Config::parse(Path::new("config.toml"), text).is_err());
}

fn temp_config_path() -> (PathBuf, PathBuf) {
    let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "poe2-auto-flask-config-test-{}-{id}",
        std::process::id()
    ));
    fs::create_dir(&dir).expect("temporary directory should be creatable");
    let path = dir.join("config.toml");
    (dir, path)
}
