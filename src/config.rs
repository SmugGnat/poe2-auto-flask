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

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PercentRange {
    pub enabled: bool,
    pub min: f32,
    pub max: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimeRange {
    pub enabled: bool,
    pub min_ms: u32,
    pub max_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub general: GeneralConfig,
    pub health: FlaskConfig,
    #[serde(deserialize_with = "FlaskConfig::deserialize_mana")]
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

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FlaskConfig {
    pub enabled: bool,
    pub threshold_percent: f32,
    pub random_threshold: PercentRange,
    pub reaction_delay: TimeRange,
    pub repeat_interval: TimeRange,
    pub critical_enabled: bool,
    pub critical_percent: f32,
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
                ..FlaskConfig::default()
            },
            mana: FlaskConfig {
                enabled: true,
                threshold_percent: 30.0,
                random_threshold: mana_range(),
                ..FlaskConfig::default()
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
            random_threshold: PercentRange {
                enabled: false,
                min: 40.0,
                max: 60.0,
            },
            reaction_delay: TimeRange {
                enabled: false,
                min_ms: 100,
                max_ms: 300,
            },
            repeat_interval: TimeRange {
                enabled: false,
                min_ms: 1000,
                max_ms: 1500,
            },
            critical_enabled: false,
            critical_percent: 25.0,
        }
    }
}

fn mana_range() -> PercentRange {
    PercentRange {
        enabled: false,
        min: 20.0,
        max: 30.0,
    }
}

impl FlaskConfig {
    // Existing profiles have a [mana] table but no range. Its suggested
    // endpoints differ from the Life defaults only when the field is absent.
    pub(crate) fn deserialize_mana<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Mana {
            #[serde(default = "mana_range")]
            random_threshold: PercentRange,
            #[serde(flatten)]
            rest: FlaskConfig,
        }
        let mana = Mana::deserialize(deserializer)?;
        Ok(Self {
            random_threshold: mana.random_threshold,
            ..mana.rest
        })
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
        // The legacy file can be shared by both games, so use the common floor.
        config.validate(Game::Poe1)?;
        config.validate_automation_key(Game::Poe1, AutomationKey::default())?;
        Ok(config)
    }

    pub fn validate(&self, game: Game) -> io::Result<()> {
        validate_flask("health", &self.health)?;
        validate_flask("mana", &self.mana)?;
        if self.mana.critical_enabled {
            return Err(invalid("Critical Life is available only for Life flasks"));
        }
        self.poe1.validate()?;
        self.custom_rules
            .validate(game, None, &self.poe1.skills.enabled_bindings()?)?;
        Ok(())
    }

    pub fn validate_automation_key(&self, game: Game, toggle: AutomationKey) -> io::Result<()> {
        self.poe1.skills.validate_toggle_key(toggle)?;
        self.custom_rules
            .validate(game, Some(toggle), &self.poe1.skills.enabled_bindings()?)?;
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
        current.validate(Game::Poe1)?;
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
    if flask.enabled && flask.random_threshold.enabled {
        format!(
            "{label} <= {}–{}%",
            flask.random_threshold.min, flask.random_threshold.max
        )
    } else if flask.enabled {
        format!("{label} <= {:.1}%", flask.threshold_percent)
    } else {
        format!("{label} OFF")
    }
}

fn validate_flask(name: &str, flask: &FlaskConfig) -> io::Result<()> {
    if !valid_percent(flask.threshold_percent) {
        return Err(invalid(format!(
            "{name}.threshold_percent must be between 1 and 99"
        )));
    }
    let range = flask.random_threshold;
    validate_percent_range(&format!("{name}.random_threshold"), range.min, range.max)?;
    if !valid_percent(flask.critical_percent) {
        return Err(invalid(format!(
            "{name}.critical_percent must be finite and between 1 and 99"
        )));
    }
    validate_time_range(
        &format!("{name}.reaction_delay"),
        flask.reaction_delay,
        0,
        10_000,
    )?;
    validate_time_range(
        &format!("{name}.repeat_interval"),
        flask.repeat_interval,
        100,
        300_000,
    )?;
    Ok(())
}

fn valid_percent(value: f32) -> bool {
    value.is_finite() && (1.0..=99.0).contains(&value)
}
fn validate_percent_range(name: &str, min: f32, max: f32) -> io::Result<()> {
    if !valid_percent(min) || !valid_percent(max) {
        return Err(invalid(format!(
            "{name} endpoints must be finite and between 1 and 99"
        )));
    }
    if min > max {
        return Err(invalid(format!("{name}.min must not exceed max")));
    }
    Ok(())
}
fn validate_time_range(name: &str, range: TimeRange, min: u32, max: u32) -> io::Result<()> {
    if range.min_ms < min || range.max_ms > max {
        return Err(invalid(format!(
            "{name} must be between {min} and {max} ms"
        )));
    }
    if range.min_ms > range.max_ms {
        return Err(invalid(format!("{name}.min_ms must not exceed max_ms")));
    }
    Ok(())
}

pub(crate) fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

#[cfg(test)]
mod tests;
