//! PoE1-specific configuration values, utility toggles, validation and status text.
//! The shared ConfigManager and Life/Mana threshold fields remain in crate::config.
use std::collections::BTreeMap;
use std::io;

use serde::{Deserialize, Serialize};

use crate::config::{invalid, Config, FlaskConfig};
use crate::input::{named_skill_key_code, AutomationKey, KeyBinding};

use super::types::{FlaskType, UniqueFlask};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Poe1Config {
    pub utility: Poe1UtilityConfig,
    pub unique: Poe1UniqueConfig,
    /// Optional gates are stored separately from Boolean unique toggles,
    /// because TOML cannot use the same key as both a bool and a table.
    pub unique_conditions: BTreeMap<UniqueFlask, UniqueConditions>,
    pub skills: Poe1SkillsConfig,
    /// Optional type-specific proximity requirements. Absent = no scan/gate.
    pub nearby: BTreeMap<FlaskType, NearbyRule>,
    /// 0 disables the optional movement gate; 100..=5000 requires continuous Run animation.
    pub quicksilver_min_run_ms: u64,
}

/// Skill-specific settings remain explicit, rather than forcing every skill to
/// use a Life threshold or the same conditions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Poe1SkillsConfig {
    pub molten_shell: MoltenShellConfig,
    pub blood_rage: BloodRageConfig,
    pub spirit_offering: OfferingConfig,
    pub bone_offering: OfferingConfig,
    pub steelskin: SteelskinConfig,
    pub bladefall_of_trarthus: BladefallOfTrarthusConfig,
    pub convocation: ConvocationConfig,
    pub focus: FocusConfig,
    pub immortal_call: ImmortalCallConfig,
}

impl Poe1SkillsConfig {
    pub fn enabled_bindings(&self) -> io::Result<Vec<KeyBinding>> {
        Ok(self
            .enabled_named_bindings()?
            .into_iter()
            .map(|(_, key)| key)
            .collect())
    }

    pub fn enabled_named_bindings(&self) -> io::Result<Vec<(&'static str, KeyBinding)>> {
        [
            (
                "Molten Shell",
                self.molten_shell.enabled,
                self.molten_shell.binding(),
            ),
            (
                "Blood Rage",
                self.blood_rage.enabled,
                self.blood_rage.binding(),
            ),
            (
                "Spirit Offering",
                self.spirit_offering.enabled,
                self.spirit_offering.binding(SPIRIT_OFFERING_PATH),
            ),
            (
                "Bone Offering",
                self.bone_offering.enabled,
                self.bone_offering.binding(BONE_OFFERING_PATH),
            ),
            (
                "Steelskin",
                self.steelskin.enabled,
                self.steelskin.binding(),
            ),
            (
                "Bladefall of Trarthus",
                self.bladefall_of_trarthus.enabled,
                self.bladefall_of_trarthus.binding(),
            ),
            (
                "Convocation",
                self.convocation.enabled,
                self.convocation.binding(),
            ),
            ("Focus", self.focus.enabled, self.focus.binding()),
            (
                "Immortal Call",
                self.immortal_call.enabled,
                self.immortal_call.binding(),
            ),
        ]
        .into_iter()
        .filter(|(_, enabled, _)| *enabled)
        .map(|(name, _, key)| key.map(|key| (name, key)))
        .collect()
    }

    pub fn validate_toggle_key(&self, toggle: AutomationKey) -> io::Result<()> {
        for binding in self.enabled_bindings()? {
            if toggle.conflicts_with(binding) {
                return Err(invalid(format!(
                    "{} is already assigned to an enabled skill. Choose a different automation key or skill keybind.",
                    toggle.label()
                )));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImmortalCallConfig {
    pub enabled: bool,
    pub threshold_percent: u8,
    /// Alternative to the Life trigger; 0 disables the Shield condition.
    pub shield_threshold_percent: u8,
    pub key: String,
}

impl Default for ImmortalCallConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_percent: 95,
            shield_threshold_percent: 0,
            key: "D".to_string(),
        }
    }
}

impl ImmortalCallConfig {
    pub fn binding(&self) -> io::Result<KeyBinding> {
        skill_binding(&self.key, "poe1.skills.immortal_call.key")
    }

    pub fn validate(&self) -> io::Result<()> {
        if !(1..=99).contains(&self.threshold_percent) {
            return Err(invalid(
                "poe1.skills.immortal_call.threshold_percent must be 1..=99",
            ));
        }
        if self.shield_threshold_percent > 99 {
            return Err(invalid(
                "poe1.skills.immortal_call.shield_threshold_percent must be 0..=99 (0 disables Shield)",
            ));
        }
        self.binding()?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConvocationConfig {
    pub enabled: bool,
    pub key: String,
}

impl Default for ConvocationConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            key: "W".to_string(),
        }
    }
}

impl ConvocationConfig {
    pub fn binding(&self) -> io::Result<KeyBinding> {
        skill_binding(&self.key, "poe1.skills.convocation.key")
    }

    pub fn validate(&self) -> io::Result<()> {
        self.binding()?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FocusConfig {
    pub enabled: bool,
    pub key: String,
    /// Zero disables the Life condition.
    pub threshold_percent: u8,
    /// Zero disables the Shield condition.
    pub shield_threshold_percent: u8,
}

impl Default for FocusConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            key: "G".to_string(),
            threshold_percent: 95,
            shield_threshold_percent: 0,
        }
    }
}

impl FocusConfig {
    pub fn binding(&self) -> io::Result<KeyBinding> {
        skill_binding(&self.key, "poe1.skills.focus.key")
    }

    pub fn validate(&self) -> io::Result<()> {
        if self.threshold_percent > 99 || self.shield_threshold_percent > 99 {
            return Err(invalid("Focus Life and Shield thresholds must be 0..=99"));
        }
        if self.enabled && self.threshold_percent == 0 && self.shield_threshold_percent == 0 {
            return Err(invalid(
                "Focus requires a Life or Shield threshold above 0%",
            ));
        }
        self.binding()?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SteelskinConfig {
    pub enabled: bool,
    pub threshold_percent: u8,
    /// Alternative to the Life trigger; 0 disables the Shield condition.
    pub shield_threshold_percent: u8,
    pub key: String,
}

impl Default for SteelskinConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_percent: 95,
            shield_threshold_percent: 0,
            key: "R".to_string(),
        }
    }
}

impl SteelskinConfig {
    pub fn binding(&self) -> io::Result<KeyBinding> {
        skill_binding(&self.key, "poe1.skills.steelskin.key")
    }

    pub fn validate(&self) -> io::Result<()> {
        if !(1..=99).contains(&self.threshold_percent) {
            return Err(invalid(
                "poe1.skills.steelskin.threshold_percent must be 1..=99",
            ));
        }
        if self.shield_threshold_percent > 99 {
            return Err(invalid(
                "poe1.skills.steelskin.shield_threshold_percent must be 0..=99 (0 disables Shield)",
            ));
        }
        self.binding()?;
        Ok(())
    }
}

/// Sustained skill: the game owns resource costs and usability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BladefallOfTrarthusConfig {
    pub enabled: bool,
    pub key: String,
}

impl Default for BladefallOfTrarthusConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            key: "F".to_string(),
        }
    }
}

impl BladefallOfTrarthusConfig {
    pub fn binding(&self) -> io::Result<KeyBinding> {
        skill_binding(&self.key, "poe1.skills.bladefall_of_trarthus.key")
    }

    pub fn validate(&self) -> io::Result<()> {
        self.binding()?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MoltenShellConfig {
    pub enabled: bool,
    pub threshold_percent: u8,
    /// Alternative to the Life trigger; 0 disables the Shield condition.
    pub shield_threshold_percent: u8,
    /// Windows keyboard key; the user must bind the same key to Molten Shell in PoE1.
    pub key: String,
}

impl Default for MoltenShellConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_percent: 95,
            shield_threshold_percent: 0,
            key: "Q".to_string(),
        }
    }
}

impl MoltenShellConfig {
    pub fn binding(&self) -> io::Result<KeyBinding> {
        skill_binding(&self.key, "poe1.skills.molten_shell.key")
    }

    pub fn validate(&self) -> io::Result<()> {
        if !(1..=99).contains(&self.threshold_percent) {
            return Err(invalid(
                "poe1.skills.molten_shell.threshold_percent must be 1..=99",
            ));
        }
        if self.shield_threshold_percent > 99 {
            return Err(invalid(
                "poe1.skills.molten_shell.shield_threshold_percent must be 0..=99 (0 disables Shield)",
            ));
        }
        self.binding()?;
        Ok(())
    }
}

/// Optional self-damaging buff preset. Nearby monsters are required by
/// default so Blood Rage doesn't activate automatically while idle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BloodRageConfig {
    pub enabled: bool,
    pub key: String,
    pub min_life_percent: u8,
    pub require_nearby_monsters: bool,
    pub nearby_radius: u16,
    pub nearby_minimum_count: u16,
}

impl Default for BloodRageConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            key: "T".to_string(),
            min_life_percent: 80,
            require_nearby_monsters: true,
            nearby_radius: 60,
            nearby_minimum_count: 1,
        }
    }
}

impl BloodRageConfig {
    pub fn binding(&self) -> io::Result<KeyBinding> {
        skill_binding(&self.key, "poe1.skills.blood_rage.key")
    }

    pub fn validate(&self) -> io::Result<()> {
        if !(1..=100).contains(&self.min_life_percent) {
            return Err(invalid(
                "poe1.skills.blood_rage.min_life_percent must be 1..=100",
            ));
        }
        if !(1..=150).contains(&self.nearby_radius) {
            return Err(invalid(
                "poe1.skills.blood_rage.nearby_radius must be 1..=150",
            ));
        }
        if !(1..=512).contains(&self.nearby_minimum_count) {
            return Err(invalid(
                "poe1.skills.blood_rage.nearby_minimum_count must be 1..=512",
            ));
        }
        self.binding()?;
        Ok(())
    }
}

/// Corpse-triggered skill. This does not manipulate the mouse or account for
/// cast duration; the ordinary skill readiness and attempt guard still apply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OfferingConfig {
    pub enabled: bool,
    pub key: String,
    pub nearby_radius: u16,
    pub nearby_minimum_count: u16,
}

pub const SPIRIT_OFFERING_PATH: &str = "poe1.skills.spirit_offering";
pub const BONE_OFFERING_PATH: &str = "poe1.skills.bone_offering";

impl Default for OfferingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            key: "E".to_string(),
            nearby_radius: 60,
            nearby_minimum_count: 1,
        }
    }
}

impl OfferingConfig {
    pub fn binding(&self, path: &str) -> io::Result<KeyBinding> {
        skill_binding(&self.key, &format!("{path}.key"))
    }

    fn validate(&self, path: &str) -> io::Result<()> {
        if !(1..=150).contains(&self.nearby_radius) {
            return Err(invalid(format!("{path}.nearby_radius must be 1..=150")));
        }
        if !(1..=512).contains(&self.nearby_minimum_count) {
            return Err(invalid(format!(
                "{path}.nearby_minimum_count must be 1..=512"
            )));
        }
        self.binding(path)?;
        Ok(())
    }
}

pub fn skill_binding(key: &str, config_path: &str) -> io::Result<KeyBinding> {
    let key = key.trim().to_ascii_uppercase();
    let invalid_format = || {
        invalid(format!(
            "{config_path} must be A-Z, 0-9, F1-F12, Right Click or Middle Click with at most one Ctrl, Shift or Alt modifier"
        ))
    };
    let (key, modifier) = match key.split_once('+') {
        Some((modifier, key)) => {
            let modifier = match modifier.trim() {
                "SHIFT" => 1,
                "CTRL" => 2,
                "ALT" => 3,
                _ => return Err(invalid_format()),
            };
            (key.trim(), modifier)
        }
        None => (key.as_str(), 0),
    };
    let vk = named_skill_key_code(key).ok_or_else(invalid_format)?;
    KeyBinding::for_skill(vk, modifier)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Poe1UtilityConfig {
    pub quicksilver: bool,
    pub granite: bool,
    pub quartz: bool,
    pub diamond: bool,
    pub jade: bool,
    pub silver: bool,
    pub basalt: bool,
    pub stibnite: bool,
    pub sulphur: bool,
    pub ruby: bool,
    pub sapphire: bool,
    pub topaz: bool,
    pub amethyst: bool,
    pub bismuth: bool,
    pub aquamarine: bool,
    pub gold: bool,
    pub corundum: bool,
    pub iron: bool,
}

impl Poe1UtilityConfig {
    pub fn enabled(&self, kind: FlaskType) -> bool {
        match kind {
            FlaskType::Quicksilver => self.quicksilver,
            FlaskType::Granite => self.granite,
            FlaskType::Quartz => self.quartz,
            FlaskType::Jade => self.jade,
            FlaskType::Silver => self.silver,
            FlaskType::Basalt => self.basalt,
            FlaskType::Stibnite => self.stibnite,
            FlaskType::Sulphur => self.sulphur,
            FlaskType::Ruby => self.ruby,
            FlaskType::Sapphire => self.sapphire,
            FlaskType::Topaz => self.topaz,
            FlaskType::Amethyst => self.amethyst,
            FlaskType::Bismuth => self.bismuth,
            FlaskType::Aquamarine => self.aquamarine,
            FlaskType::Gold => self.gold,
            FlaskType::Corundum => self.corundum,
            FlaskType::Iron => self.iron,
            FlaskType::Diamond => self.diamond,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Poe1UniqueConfig {
    pub writhing_jar: bool,
}

impl Poe1UniqueConfig {
    pub fn enabled(&self, kind: UniqueFlask) -> bool {
        match kind {
            UniqueFlask::WrithingJar => self.writhing_jar,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UniqueConditions {
    pub nearby: Option<NearbyRule>,
}

/// Ordering is cumulative: Rare permits Rare or Unique, Normal permits all four.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MinimumRarity {
    #[default]
    Normal,
    Magic,
    Rare,
    Unique,
}

impl MinimumRarity {
    pub fn first_index(self) -> usize {
        match self {
            Self::Normal => 0,
            Self::Magic => 1,
            Self::Rare => 2,
            Self::Unique => 3,
        }
    }
}

/// A table's presence adds a nearby gate; enabled=false temporarily disables it.
/// All numeric values use the same grid-unit scale as --debug --nearby.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NearbyRule {
    pub enabled: bool,
    pub radius: u16,
    pub minimum_count: u16,
    pub minimum_rarity: MinimumRarity,
}

impl Default for NearbyRule {
    fn default() -> Self {
        Self {
            enabled: true,
            radius: 60,
            minimum_count: 1,
            minimum_rarity: MinimumRarity::Normal,
        }
    }
}

/// Startup and hot-reload status use one compact, grouped layout.
/// Each utility's gates are displayed with that utility, never as a
/// separate repeated section.
impl Config {
    pub fn poe1_summary(&self) -> String {
        let mut flasks = Vec::new();
        for kind in crate::poe1::types::UTILITY_TYPES {
            if !self.poe1.utility.enabled(kind) {
                continue;
            }

            let mut gates = Vec::new();
            if kind == FlaskType::Quicksilver && self.poe1.quicksilver_min_run_ms != 0 {
                gates.push(format!("run >={}ms", self.poe1.quicksilver_min_run_ms));
            }
            if let Some(rule) = self.poe1.nearby.get(&kind).filter(|rule| rule.enabled) {
                gates.push(nearby_summary(
                    rule.minimum_count,
                    rule.minimum_rarity,
                    rule.radius,
                ));
            }
            flasks.push(summary_entry(kind.name(), &gates));
        }

        for unique in [UniqueFlask::WrithingJar] {
            if !self.poe1.unique.enabled(unique) {
                continue;
            }
            let mut gates = Vec::new();
            if let Some(rule) = self
                .poe1
                .unique_conditions
                .get(&unique)
                .and_then(|conditions| conditions.nearby)
                .filter(|rule| rule.enabled)
            {
                gates.push(nearby_summary(
                    rule.minimum_count,
                    rule.minimum_rarity,
                    rule.radius,
                ));
            }
            flasks.push(summary_entry(unique.name(), &gates));
        }

        let mut skills = Vec::new();
        let convocation = &self.poe1.skills.convocation;
        if convocation.enabled {
            skills.push(summary_entry(
                "Convocation",
                std::slice::from_ref(&convocation.key),
            ));
        }
        let focus = &self.poe1.skills.focus;
        if focus.enabled {
            skills.push(summary_entry(
                "Focus",
                &resource_threshold_summary(
                    &focus.key,
                    focus.threshold_percent,
                    focus.shield_threshold_percent,
                ),
            ));
        }
        let bladefall = &self.poe1.skills.bladefall_of_trarthus;
        if bladefall.enabled {
            skills.push(summary_entry(
                "Bladefall of Trarthus",
                std::slice::from_ref(&bladefall.key),
            ));
        }
        let call = &self.poe1.skills.immortal_call;
        if call.enabled {
            skills.push(summary_entry(
                "Immortal Call",
                &resource_threshold_summary(
                    &call.key,
                    call.threshold_percent,
                    call.shield_threshold_percent,
                ),
            ));
        }
        let shell = &self.poe1.skills.molten_shell;
        if shell.enabled {
            skills.push(summary_entry(
                "Molten Shell",
                &resource_threshold_summary(
                    &shell.key,
                    shell.threshold_percent,
                    shell.shield_threshold_percent,
                ),
            ));
        }
        let blood = &self.poe1.skills.blood_rage;
        if blood.enabled {
            let mut gates = vec![
                blood.key.clone(),
                format!("Life >={}%", blood.min_life_percent),
            ];
            if blood.require_nearby_monsters {
                gates.push(nearby_summary(
                    blood.nearby_minimum_count,
                    MinimumRarity::Normal,
                    blood.nearby_radius,
                ));
            }
            skills.push(summary_entry("Blood Rage", &gates));
        }
        for (label, offering) in [
            ("Spirit Offering", &self.poe1.skills.spirit_offering),
            ("Bone Offering", &self.poe1.skills.bone_offering),
        ] {
            if offering.enabled {
                skills.push(summary_entry(
                    label,
                    &[
                        offering.key.clone(),
                        format!(
                            "corpses >={} @{}",
                            offering.nearby_minimum_count, offering.nearby_radius
                        ),
                    ],
                ));
            }
        }
        let steel = &self.poe1.skills.steelskin;
        if steel.enabled {
            skills.push(summary_entry(
                "Steelskin",
                &resource_threshold_summary(
                    &steel.key,
                    steel.threshold_percent,
                    steel.shield_threshold_percent,
                ),
            ));
        }

        format!(
            "Options : Hideout {}\nLife    : {}\nMana    : {}\n{}\n{}",
            if self.general.enable_in_hideout {
                "ON"
            } else {
                "OFF"
            },
            threshold_summary(&self.health),
            threshold_summary(&self.mana),
            summary_group("Flasks", &flasks),
            summary_group("Skills", &skills),
        )
    }
}

fn threshold_summary(config: &FlaskConfig) -> String {
    if config.enabled {
        format!("<={}%", config.threshold_percent)
    } else {
        "OFF".to_string()
    }
}

fn resource_threshold_summary(key: &str, life: u8, shield: u8) -> Vec<String> {
    let threshold = match (life, shield) {
        (0, shield) => format!("Shield <={shield}%"),
        (life, 0) => format!("Life <={life}%"),
        (life, shield) => format!("Life <={life}% OR Shield <={shield}%"),
    };
    vec![key.to_string(), threshold]
}

fn nearby_summary(count: u16, rarity: MinimumRarity, radius: u16) -> String {
    format!("nearby >={count} {rarity:?}+ @{radius}")
}

fn summary_entry(name: &str, details: &[String]) -> String {
    if details.is_empty() {
        name.to_string()
    } else {
        format!("{name} [{}]", details.join(", "))
    }
}

fn summary_group(label: &str, entries: &[String]) -> String {
    if entries.is_empty() {
        format!("{label:<7} : OFF")
    } else {
        format!("{label:<7} : {}", entries.join("\n          "))
    }
}

impl Poe1Config {
    pub(crate) fn validate(&self) -> io::Result<()> {
        self.skills.molten_shell.validate()?;
        self.skills.blood_rage.validate()?;
        self.skills.spirit_offering.validate(SPIRIT_OFFERING_PATH)?;
        self.skills.bone_offering.validate(BONE_OFFERING_PATH)?;
        self.skills.steelskin.validate()?;
        self.skills.bladefall_of_trarthus.validate()?;
        self.skills.convocation.validate()?;
        self.skills.focus.validate()?;
        self.skills.immortal_call.validate()?;
        let enabled_keys = self.skills.enabled_bindings()?;
        for (index, key) in enabled_keys.iter().enumerate() {
            if enabled_keys[index + 1..].contains(key) {
                return Err(invalid(
                    "enabled PoE1 skill presets cannot use the same key",
                ));
            }
        }
        let ms = self.quicksilver_min_run_ms;
        if ms != 0 && !(100..=5000).contains(&ms) {
            return Err(invalid(
                "poe1.quicksilver_min_run_ms must be 0 (off) or 100..=5000",
            ));
        }
        for (kind, rule) in &self.nearby {
            if !crate::poe1::types::UTILITY_TYPES.contains(kind) {
                return Err(invalid(format!(
                    "PoE1 nearby rules only support utility flasks: {kind:?}"
                )));
            }
            if !(1..=150).contains(&rule.radius) || !(1..=512).contains(&rule.minimum_count) {
                return Err(invalid(format!(
                    "poe1.nearby.{} requires radius 1..=150 and minimum_count 1..=512",
                    kind.name().to_ascii_lowercase()
                )));
            }
        }
        for (kind, conditions) in &self.unique_conditions {
            if let Some(rule) = conditions.nearby {
                if !(1..=150).contains(&rule.radius) || !(1..=512).contains(&rule.minimum_count) {
                    return Err(invalid(format!(
                        "poe1.unique_conditions.{kind:?}.nearby requires radius 1..=150 and minimum_count 1..=512"
                    )));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod summary_tests {
    use super::*;

    #[test]
    fn unique_status_keeps_optional_nearby_gate_with_its_owner() {
        let mut config = Config::default();
        config.poe1.unique.writhing_jar = true;
        assert!(config
            .poe1_summary()
            .contains("Flasks  : Writhing Jar\nSkills"));
        config.poe1.unique_conditions.insert(
            UniqueFlask::WrithingJar,
            UniqueConditions {
                nearby: Some(NearbyRule::default()),
            },
        );
        assert!(config
            .poe1_summary()
            .contains("Flasks  : Writhing Jar [nearby >=1 Normal+ @60]"));
    }

    #[test]
    fn grouped_status_keeps_all_conditions_with_their_owners() {
        let mut config = Config::default();
        config.health.threshold_percent = 50.0;
        config.mana.threshold_percent = 25.0;
        config.poe1.utility.quicksilver = true;
        config.poe1.utility.granite = true;
        config.poe1.quicksilver_min_run_ms = 500;
        config
            .poe1
            .nearby
            .insert(FlaskType::Granite, NearbyRule::default());
        config.poe1.skills.molten_shell.enabled = true;
        config.poe1.skills.molten_shell.key = "R".into();
        config.poe1.skills.blood_rage.enabled = true;
        config.poe1.skills.blood_rage.key = "T".into();

        assert_eq!(
            config.poe1_summary(),
            concat!(
                "Options : Hideout OFF\n",
                "Life    : <=50%\n",
                "Mana    : <=25%\n",
                "Flasks  : Quicksilver [run >=500ms]\n",
                "          Granite [nearby >=1 Normal+ @60]\n",
                "Skills  : Molten Shell [R, Life <=95%]\n",
                "          Blood Rage [T, Life >=80%, nearby >=1 Normal+ @60]",
            )
        );
    }

    #[test]
    fn grouped_status_only_shows_enabled_conditions_and_handles_empty_groups() {
        let mut config = Config::default();
        config.health.enabled = false;
        config.mana.enabled = false;
        config.general.enable_in_hideout = true;
        config.poe1.quicksilver_min_run_ms = 500;
        config
            .poe1
            .nearby
            .insert(FlaskType::Granite, NearbyRule::default());

        assert_eq!(
            config.poe1_summary(),
            "Options : Hideout ON\nLife    : OFF\nMana    : OFF\nFlasks  : OFF\nSkills  : OFF"
        );

        config.poe1.utility.granite = true;
        let rule = config.poe1.nearby.get_mut(&FlaskType::Granite).unwrap();
        rule.minimum_count = 2;
        rule.minimum_rarity = MinimumRarity::Magic;
        rule.radius = 40;
        config.poe1.skills.blood_rage.enabled = true;
        config.poe1.skills.blood_rage.require_nearby_monsters = false;

        assert_eq!(
            config.poe1_summary(),
            "Options : Hideout ON\nLife    : OFF\nMana    : OFF\nFlasks  : Granite [nearby >=2 Magic+ @40]\nSkills  : Blood Rage [T, Life >=80%]"
        );
    }
    #[test]
    fn offering_summary_uses_existing_skill_group() {
        let mut config = Config::default();
        config.poe1.skills.spirit_offering.enabled = true;
        config.poe1.skills.spirit_offering.key = "E".into();
        config.poe1.skills.spirit_offering.nearby_minimum_count = 2;
        config.poe1.skills.spirit_offering.nearby_radius = 50;
        assert!(config
            .poe1_summary()
            .contains("Skills  : Spirit Offering [E, corpses >=2 @50]"));
    }
}
