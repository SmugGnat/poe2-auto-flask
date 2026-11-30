use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::file_watch::{file_stamp, FileStamp};
use crate::game::Game;
use crate::input::AutomationKey;
use crate::poe1::config::Poe1Config;
use crate::profiles::{ProfileStartup, ProfileStore};
use crate::rules::RuleSettings;

const DEFAULT_CONFIG_TEXT: &str = include_str!("../config.example.toml");
const CONFIG_PATH_ENV: &str = "POE2_AUTO_FLASK_CONFIG";
const PROFILE_ROOT_ENV: &str = "POE2_AUTO_FLASK_PROFILE_DIR";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub general: GeneralConfig,
    pub health: FlaskConfig,
    pub mana: FlaskConfig,
    pub poe1: Poe1Config,
    #[serde(skip_serializing_if = "RuleSettings::is_default")]
    pub custom_rules: RuleSettings,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralConfig {
    pub enable_in_hideout: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FlaskConfig {
    pub enabled: bool,
    pub threshold_percent: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigStartup {
    Loaded,
    Created,
    Migrated,
    BuiltInFallback(String),
}

pub struct ConfigManager {
    current: Config,
    path: PathBuf,
    observed_stamp: Option<FileStamp>,
    file_present: bool,
    current_from_file: bool,
    startup: ConfigStartup,
    last_read_error: Option<String>,
    profiles: Option<ProfileStore>,
}

pub enum ConfigReload {
    Unchanged,
    Reloaded,
    ProfileSwitched,
    Removed,
    Invalid(String),
    ReadError(String),
}

impl Default for Config {
    fn default() -> Self {
        Self {
            general: GeneralConfig::default(),
            health: FlaskConfig {
                enabled: true,
                threshold_percent: 60.0,
            },
            mana: FlaskConfig {
                enabled: true,
                threshold_percent: 30.0,
            },
            poe1: Poe1Config::default(),
            custom_rules: RuleSettings::default(),
        }
    }
}

impl Default for FlaskConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_percent: 50.0,
        }
    }
}

impl Config {
    pub fn poe2_summary(&self) -> String {
        format!(
            "{} | {} | Hideout {}",
            flask_summary("Life", &self.health),
            flask_summary("Mana", &self.mana),
            if self.general.enable_in_hideout {
                "ON"
            } else {
                "OFF"
            }
        )
    }

    pub(crate) fn parse(path: &Path, text: &str) -> io::Result<Self> {
        let config: Self = toml::from_str(text).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("failed to parse {}: {error}", path.display()),
            )
        })?;
        config.validate()?;
        config.validate_automation_key(AutomationKey::default())?;
        Ok(config)
    }

    pub fn validate(&self) -> io::Result<()> {
        validate_flask("health", &self.health)?;
        validate_flask("mana", &self.mana)?;
        self.poe1.validate()?;
        self.custom_rules
            .validate(None, &self.poe1.skills.enabled_bindings()?)?;
        Ok(())
    }

    pub fn validate_automation_key(&self, toggle: AutomationKey) -> io::Result<()> {
        self.poe1.skills.validate_toggle_key(toggle)?;
        self.custom_rules
            .validate(Some(toggle), &self.poe1.skills.enabled_bindings()?)?;
        Ok(())
    }
}

impl ConfigManager {
    pub fn load_default() -> io::Result<Self> {
        if let Some(path) = std::env::var_os(CONFIG_PATH_ENV).filter(|path| !path.is_empty()) {
            return Self::load(PathBuf::from(path));
        }

        let exe = std::env::current_exe()?;
        let legacy_path = exe
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("config.toml");

        // The Linux AppImage launcher passes its XDG profile directory mapped
        // through Wine's Z: drive. Both UI and helper must share this root;
        // POE2_AUTO_FLASK_CONFIG remains an explicit legacy single-file override.
        let shared_root = std::env::var_os(PROFILE_ROOT_ENV)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        let path = shared_root
            .as_ref()
            .map(|root| root.join("config.toml"))
            .or_else(|| {
                std::env::var_os("APPDATA")
                    .filter(|path| !path.is_empty())
                    .map(PathBuf::from)
                    .map(|path| path.join("poe2-auto-flask").join("config.toml"))
            })
            .unwrap_or_else(|| legacy_path.clone());

        // When explicitly sharing an XDG directory, migrate that directory's
        // existing legacy config.toml rather than the executable's copy.
        // Migration preserves the original config.toml.
        let root = path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let legacy = if shared_root.is_some() {
            path.as_path()
        } else {
            &legacy_path
        };
        Self::load_profiles(root, legacy)
    }

    pub fn load_profiles(root: PathBuf, legacy: &Path) -> io::Result<Self> {
        let path = root.join("settings.toml");
        let (profiles, status) = ProfileStore::open(root, legacy)?;
        let startup = match status {
            ProfileStartup::Loaded => ConfigStartup::Loaded,
            ProfileStartup::Created => ConfigStartup::Created,
            ProfileStartup::Migrated => ConfigStartup::Migrated,
        };
        Ok(Self {
            current: profiles.current().clone(),
            path,
            observed_stamp: None,
            file_present: true,
            current_from_file: true,
            startup,
            last_read_error: None,
            profiles: Some(profiles),
        })
    }

    fn load(path: PathBuf) -> io::Result<Self> {
        if let Some(stamp) = file_stamp(&path)? {
            return Self::load_existing(path, stamp, ConfigStartup::Loaded);
        }

        let current = Config::default();
        current.validate()?;
        create_parent_directory(&path)?;

        match create_default_config(&path) {
            Ok(()) => {
                let stamp = file_stamp(&path)?.ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::NotFound,
                        format!("{} disappeared after creation", path.display()),
                    )
                })?;
                Ok(Self {
                    current,
                    path,
                    observed_stamp: Some(stamp),
                    file_present: true,
                    current_from_file: true,
                    startup: ConfigStartup::Created,
                    last_read_error: None,
                    profiles: None,
                })
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let stamp = file_stamp(&path)?.ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::NotFound,
                        format!("{} disappeared while opening it", path.display()),
                    )
                })?;
                Self::load_existing(path, stamp, ConfigStartup::Loaded)
            }
            Err(error) => Ok(Self {
                current,
                path,
                observed_stamp: None,
                file_present: false,
                current_from_file: false,
                startup: ConfigStartup::BuiltInFallback(error.to_string()),
                last_read_error: None,
                profiles: None,
            }),
        }
    }

    fn load_existing(path: PathBuf, stamp: FileStamp, startup: ConfigStartup) -> io::Result<Self> {
        let text = fs::read_to_string(&path)?;
        let current = Config::parse(&path, &text)?;
        Ok(Self {
            current,
            path,
            observed_stamp: Some(stamp),
            file_present: true,
            current_from_file: true,
            startup,
            last_read_error: None,
            profiles: None,
        })
    }

    /// The game is selected after process identification, before its policy
    /// starts. Selecting a game loads that game's independently active profile.
    pub fn select_game(&mut self, game: Game) -> io::Result<()> {
        if let Some(profiles) = &mut self.profiles {
            profiles.select_game(game)?;
            self.current = profiles.current().clone();
        }
        Ok(())
    }

    pub fn current(&self) -> &Config {
        &self.current
    }

    pub fn active_profile_id(&self) -> Option<&str> {
        self.profiles.as_ref().map(ProfileStore::active_profile_id)
    }

    pub fn automation_key(&self) -> AutomationKey {
        self.profiles
            .as_ref()
            .map_or_else(AutomationKey::default, |profiles| {
                profiles.settings().automation_key
            })
    }

    pub fn current_from_file(&self) -> bool {
        self.current_from_file
    }

    pub fn startup(&self) -> &ConfigStartup {
        &self.startup
    }

    pub fn check_for_reload(&mut self) -> ConfigReload {
        if let Some(profiles) = &mut self.profiles {
            let result = profiles.check_for_reload();
            if matches!(
                result,
                ConfigReload::Reloaded | ConfigReload::ProfileSwitched
            ) {
                self.current = profiles.current().clone();
            }
            return result;
        }
        let stamp = match file_stamp(&self.path) {
            Ok(stamp) => stamp,
            Err(error) => return self.read_error(error.to_string()),
        };

        if stamp == self.observed_stamp {
            return ConfigReload::Unchanged;
        }

        let Some(stamp) = stamp else {
            self.observed_stamp = None;
            self.last_read_error = None;
            if self.file_present {
                self.file_present = false;
                return ConfigReload::Removed;
            }
            return ConfigReload::Unchanged;
        };

        match fs::read_to_string(&self.path) {
            Ok(text) => match Config::parse(&self.path, &text) {
                Ok(config) => {
                    self.current = config;
                    self.current_from_file = true;
                    self.file_present = true;
                    self.observed_stamp = Some(stamp);
                    self.last_read_error = None;
                    ConfigReload::Reloaded
                }
                Err(error) => {
                    self.file_present = true;
                    self.observed_stamp = Some(stamp);
                    self.last_read_error = None;
                    ConfigReload::Invalid(error.to_string())
                }
            },
            Err(error) => self.read_error(error.to_string()),
        }
    }

    fn read_error(&mut self, message: String) -> ConfigReload {
        if self.last_read_error.as_ref() == Some(&message) {
            ConfigReload::Unchanged
        } else {
            self.last_read_error = Some(message.clone());
            ConfigReload::ReadError(message)
        }
    }
}

fn create_parent_directory(path: &Path) -> io::Result<()> {
    let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    else {
        return Ok(());
    };
    fs::create_dir_all(parent)
}

fn create_default_config(path: &Path) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    if let Err(error) = file
        .write_all(DEFAULT_CONFIG_TEXT.as_bytes())
        .and_then(|_| file.flush())
    {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}

pub(crate) fn flask_summary(label: &str, flask: &FlaskConfig) -> String {
    if flask.enabled {
        format!("{label} <= {:.1}%", flask.threshold_percent)
    } else {
        format!("{label} OFF")
    }
}

fn validate_flask(name: &str, flask: &FlaskConfig) -> io::Result<()> {
    if !(1.0..=99.0).contains(&flask.threshold_percent) {
        return Err(invalid(format!(
            "{name}.threshold_percent must be between 1 and 99"
        )));
    }
    Ok(())
}

pub(crate) fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::{Config, ConfigManager, ConfigStartup, DEFAULT_CONFIG_TEXT};
    use crate::poe1::types::FlaskType;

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
        let shield = parse("enabled = true\nthreshold_percent = 0\nshield_threshold_percent = 80\nkey = \"Ctrl+G\"").unwrap();
        assert!(shield
            .poe1_summary()
            .contains("Focus [Ctrl+G, Shield <=80%]"));
        assert_eq!(
            Config::parse(Path::new("test.toml"), &toml::to_string(&shield).unwrap()).unwrap(),
            shield
        );
        assert!(
            parse("enabled = true\nthreshold_percent = 0\nshield_threshold_percent = 0").is_err()
        );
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
        assert!(
            Config::parse(Path::new("test.toml"), "[poe1.nearby.life]\nradius = 60\n").is_err()
        );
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
}
