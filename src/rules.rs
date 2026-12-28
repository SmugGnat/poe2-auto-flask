//! Profile-owned, bounded custom rules shared by both game adapters.
use std::collections::BTreeSet;
use std::io;

use serde::{Deserialize, Serialize};

use crate::config::invalid;
use crate::game::Game;
use crate::input::condition::InputCondition;
use crate::input::{AutomationKey, KeyBinding};
use crate::poe1::config::skill_binding;

pub const MAX_RULES: usize = 32;
pub const MAX_BRANCHES: usize = 8;
pub const MAX_GROUPS: usize = 8;
pub const MAX_CONDITIONS: usize = 16;
pub const FORTIFICATION_BUFF: &str = "fortification";
pub const MAX_FLASK_SLOT: u8 = 5;
pub(crate) const WEAPON_SET_COUNT: u32 = 3;

pub fn stack_buff_id(id: &str) -> &str {
    if id.eq_ignore_ascii_case("fortify") {
        FORTIFICATION_BUFF
    } else {
        id
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleField {
    Name,
    Skill,
    Flask,
    Key,
    Interval,
    MovementDuration,
    Target,
    EnemyBuff,
    EntitySkill,
    SourceSkill,
    Value,
    Evaluator,
    Radius,
    Rarity,
    Input,
    InputDuration,
}

#[derive(Debug)]
pub struct RuleFieldError {
    pub rule_id: u32,
    pub branch: usize,
    pub condition: Option<(usize, usize)>,
    pub field: RuleField,
    rule_name: String,
    block_count: usize,
    message: String,
}

impl std::fmt::Display for RuleFieldError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{} · ", self.rule_name)?;
        if self.block_count > 1 && self.field != RuleField::Name {
            write!(formatter, "When/Then {} · ", self.branch + 1)?;
        }
        if let Some((group, condition)) = self.condition {
            write!(
                formatter,
                "Group {} · Condition {} · ",
                group + 1,
                condition + 1
            )?;
        }
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for RuleFieldError {}

impl RuleFieldError {
    pub fn description(&self) -> &str {
        &self.message
    }

    pub fn key_conflict(rule: &Rule, block: usize, message: impl Into<String>) -> io::Error {
        Self::at(rule, block, None, RuleField::Key, message)
    }

    pub(crate) fn at(
        rule: &Rule,
        branch: usize,
        condition: Option<(usize, usize)>,
        field: RuleField,
        message: impl Into<String>,
    ) -> io::Error {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            Self {
                rule_id: rule.id,
                branch,
                condition,
                field,
                rule_name: if rule.name.trim().is_empty() {
                    "Unnamed Rule".into()
                } else {
                    rule.name.clone()
                },
                block_count: rule.branches.len(),
                message: message.into(),
            },
        )
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RuleSettings {
    pub enabled: bool,
    pub rules: Vec<Rule>,
}

impl RuleSettings {
    pub fn is_default(&self) -> bool {
        !self.enabled && self.rules.is_empty()
    }

    pub fn validate(
        &self,
        game: Game,
        toggle: Option<AutomationKey>,
        reserved: &[KeyBinding],
    ) -> io::Result<()> {
        if self.rules.len() > MAX_RULES {
            return Err(invalid(format!(
                "Custom rules are limited to {MAX_RULES} per profile"
            )));
        }
        let mut ids = BTreeSet::new();
        let mut owners: Vec<(KeyBinding, &Rule)> = Vec::new();
        for rule in &self.rules {
            if rule.id == 0 || !ids.insert(rule.id) {
                return Err(invalid("Custom rules require distinct, nonzero IDs"));
            }
            rule.validate(game)?;
            for (index, branch) in rule
                .branches
                .iter()
                .enumerate()
                .filter(|_| self.enabled && rule.enabled)
            {
                let Some(key) = branch.action.binding()? else {
                    continue;
                };
                let key_error =
                    |message| RuleFieldError::at(rule, index, None, RuleField::Key, message);
                if toggle.is_some_and(|toggle| toggle.conflicts_with(key)) {
                    return Err(key_error(
                        "Choose a key other than the automation shortcut".into(),
                    ));
                }
                if reserved.contains(&key) {
                    return Err(key_error(format!(
                        "{} is already assigned to a preset",
                        key.label()
                    )));
                }
                if let Some((_, other)) = owners
                    .iter()
                    .find(|(k, other)| *k == key && other.id != rule.id)
                {
                    return Err(key_error(format!(
                        "{} is already used by {}",
                        key.label(),
                        other.name
                    )));
                }
                owners.push((key, rule));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: u32,
    pub name: String,
    pub enabled: bool,
    pub branches: Vec<Branch>,
}

impl Rule {
    pub fn new(id: u32) -> Self {
        Self {
            id,
            name: "New Rule".into(),
            enabled: false,
            branches: vec![Branch::default()],
        }
    }

    fn validate(&self, game: Game) -> io::Result<()> {
        if self.name.trim().is_empty()
            || self.name.chars().count() > 80
            || self.name.chars().any(char::is_control)
        {
            return Err(RuleFieldError::at(
                self,
                0,
                None,
                RuleField::Name,
                "Enter a rule name of 1–80 characters",
            ));
        }
        if !(1..=MAX_BRANCHES).contains(&self.branches.len()) {
            return Err(invalid(format!(
                "{} needs 1–{MAX_BRANCHES} When/Then blocks",
                self.name
            )));
        }
        for (index, branch) in self.branches.iter().enumerate() {
            branch.validate(game, self, index)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Branch {
    pub mode: MatchMode,
    pub groups: Vec<Group>,
    pub action: RuleAction,
}

impl Default for Branch {
    fn default() -> Self {
        Self {
            mode: MatchMode::All,
            groups: vec![Group::default()],
            action: RuleAction::default(),
        }
    }
}

impl Branch {
    fn validate(&self, game: Game, rule: &Rule, index: usize) -> io::Result<()> {
        if !(1..=MAX_GROUPS).contains(&self.groups.len()) {
            return Err(invalid(format!(
                "{} · Use 1–{MAX_GROUPS} condition groups",
                rule.name
            )));
        }
        for (i, group) in self.groups.iter().enumerate() {
            if !(1..=MAX_CONDITIONS).contains(&group.conditions.len()) {
                return Err(invalid(format!(
                    "{} · Group {} needs 1–{MAX_CONDITIONS} conditions",
                    rule.name,
                    i + 1
                )));
            }
            for (j, condition) in group.conditions.iter().enumerate() {
                condition.validate().map_err(|(field, message)| {
                    RuleFieldError::at(rule, index, Some((i, j)), field, message)
                })?;
            }
        }
        self.action
            .validate(game)
            .map_err(|(field, message)| RuleFieldError::at(rule, index, None, field, message))
    }

    pub fn evaluate(&self, mut observe: impl FnMut(&Condition) -> Option<f64>) -> Match {
        self.mode.fold(self.groups.iter().map(|group| {
            group.mode.fold(
                group
                    .conditions
                    .iter()
                    .map(|condition| condition.matches(observe(condition))),
            )
        }))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub mode: MatchMode,
    pub conditions: Vec<Condition>,
}

impl Default for Group {
    fn default() -> Self {
        Self {
            mode: MatchMode::All,
            conditions: vec![Condition::default()],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchMode {
    All,
    Any,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Match {
    Yes,
    No,
    Unavailable,
}

impl MatchMode {
    pub fn fold(self, values: impl Iterator<Item = Match>) -> Match {
        let decisive = if self == Self::All {
            Match::No
        } else {
            Match::Yes
        };
        let mut unknown = false;
        let mut any = false;
        for value in values {
            any = true;
            if value == decisive {
                return decisive;
            }
            unknown |= value == Match::Unavailable;
        }
        if unknown || !any {
            Match::Unavailable
        } else if self == Self::All {
            Match::Yes
        } else {
            Match::No
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Evaluator {
    Equal,
    NotEqual,
    Greater,
    AtLeast,
    Less,
    AtMost,
}

impl Evaluator {
    pub const ALL: [Self; 6] = [
        Self::Equal,
        Self::NotEqual,
        Self::Greater,
        Self::AtLeast,
        Self::Less,
        Self::AtMost,
    ];
    pub const LABELS: [&'static str; 6] = [
        "Equal to",
        "Not equal to",
        "Greater than",
        "At least",
        "Less than",
        "At most",
    ];

    pub fn test(self, actual: f64, expected: f64) -> bool {
        match self {
            Self::Equal => actual == expected,
            Self::NotEqual => actual != expected,
            Self::Greater => actual > expected,
            Self::AtLeast => actual >= expected,
            Self::Less => actual < expected,
            Self::AtMost => actual <= expected,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Input,
    LifePercent,
    ManaPercent,
    ShieldPercent,
    Life,
    Mana,
    Shield,
    Ward,
    WardPercent,
    Rage,
    Darkness,
    HitEnemyRecently,
    WeaponSet,
    PlayerBuff,
    BuffCopies,
    BuffSeconds,
    BuffStacks,
    NearbyEnemies,
    NearbyCorpses,
    SkillPresent,
    SkillReady,
    SkillUsesRemaining,
    SkillCombo,
    SkillAmmo,
    SkillGlory,
    SkillMonsterPower,
    ExertedAttacks,
    AreaName,
    AreaType,
    OwnedBoneOffering,
    OwnedEntityCount,
    OwnedEntityBuff,
}

impl Field {
    pub fn supports(self, game: Game) -> bool {
        if matches!(
            self,
            Self::Rage
                | Self::Darkness
                | Self::HitEnemyRecently
                | Self::WeaponSet
                | Self::SkillCombo
                | Self::SkillAmmo
                | Self::SkillGlory
                | Self::SkillMonsterPower
                | Self::Ward
                | Self::WardPercent
        ) {
            return game == Game::Poe2;
        }
        game == Game::Poe1
            || matches!(
                self,
                Self::LifePercent
                    | Self::Input
                    | Self::ManaPercent
                    | Self::ShieldPercent
                    | Self::Life
                    | Self::Mana
                    | Self::Shield
                    | Self::AreaName
                    | Self::AreaType
                    | Self::PlayerBuff
                    | Self::BuffCopies
                    | Self::BuffSeconds
                    | Self::BuffStacks
                    | Self::SkillPresent
                    | Self::SkillReady
                    | Self::SkillUsesRemaining
                    | Self::NearbyEnemies
                    | Self::NearbyCorpses
                    | Self::OwnedEntityCount
                    | Self::OwnedEntityBuff
            )
    }

    pub fn uses_id(self) -> bool {
        matches!(
            self,
            Self::PlayerBuff
                | Self::BuffCopies
                | Self::BuffSeconds
                | Self::BuffStacks
                | Self::SkillPresent
                | Self::SkillReady
                | Self::SkillUsesRemaining
                | Self::SkillCombo
                | Self::SkillAmmo
                | Self::SkillGlory
                | Self::SkillMonsterPower
                | Self::ExertedAttacks
                | Self::AreaName
                | Self::AreaType
                | Self::OwnedEntityBuff
        )
    }

    pub fn is_buff(self) -> bool {
        matches!(
            self,
            Self::PlayerBuff | Self::BuffCopies | Self::BuffSeconds | Self::BuffStacks
        )
    }

    pub fn is_skill(self) -> bool {
        matches!(
            self,
            Self::SkillPresent
                | Self::SkillReady
                | Self::SkillUsesRemaining
                | Self::SkillCombo
                | Self::SkillAmmo
                | Self::SkillGlory
                | Self::SkillMonsterPower
                | Self::ExertedAttacks
        )
    }

    pub fn is_nearby(self) -> bool {
        matches!(self, Self::NearbyEnemies | Self::NearbyCorpses)
    }

    pub fn is_owned_entity(self) -> bool {
        matches!(
            self,
            Self::OwnedEntityCount | Self::OwnedEntityBuff | Self::OwnedBoneOffering
        )
    }

    pub fn is_boolean(self) -> bool {
        matches!(
            self,
            Self::PlayerBuff
                | Self::Input
                | Self::HitEnemyRecently
                | Self::SkillPresent
                | Self::SkillReady
                | Self::AreaName
                | Self::AreaType
                | Self::OwnedBoneOffering
                | Self::OwnedEntityBuff
        )
    }

    pub fn max(self) -> u32 {
        match self {
            Self::LifePercent | Self::ManaPercent | Self::ShieldPercent | Self::WardPercent => 100,
            Self::Life | Self::Mana | Self::Shield | Self::Ward => 10_000_000,
            Self::BuffSeconds => 86_400,
            Self::Rage | Self::BuffStacks | Self::ExertedAttacks => i16::MAX as u32,
            Self::Darkness => u16::MAX as u32,
            Self::WeaponSet => WEAPON_SET_COUNT,
            Self::SkillUsesRemaining | Self::SkillCombo => 128,
            Self::SkillAmmo | Self::SkillGlory | Self::SkillMonsterPower => u16::MAX as u32,
            Self::OwnedEntityCount => 128,
            Self::BuffCopies | Self::NearbyEnemies | Self::NearbyCorpses => 512,
            _ => 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Condition {
    pub field: Field,
    pub evaluator: Evaluator,
    pub value: u32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub entity_skill: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source_skill: String,
    pub radius: u16,
    pub rarity: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<InputCondition>,
    #[serde(skip_serializing_if = "EnemyBuffFilter::is_default")]
    pub enemy_buff: EnemyBuffFilter,
    #[serde(skip_serializing_if = "DistanceFilter::is_default")]
    pub distance: DistanceFilter,
}

impl Default for Condition {
    fn default() -> Self {
        Self {
            field: Field::LifePercent,
            evaluator: Evaluator::AtLeast,
            value: 80,
            id: String::new(),
            entity_skill: String::new(),
            source_skill: String::new(),
            radius: 60,
            rarity: 0,
            input: None,
            enemy_buff: EnemyBuffFilter::default(),
            distance: DistanceFilter::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DistanceFilter {
    pub enabled: bool,
    pub evaluator: Evaluator,
}

impl Default for DistanceFilter {
    fn default() -> Self {
        Self {
            enabled: false,
            evaluator: Evaluator::AtMost,
        }
    }
}

impl DistanceFilter {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Compare squared grid distances to avoid rounding or a square root per entity.
    /// A failed position must remain unavailable, never an apparent count of zero.
    pub fn count(&self, squared: &[f32], radius: u16) -> Option<usize> {
        if !self.enabled {
            return Some(squared.len());
        }
        if squared
            .iter()
            .any(|distance| !distance.is_finite() || *distance < 0.0)
        {
            return None;
        }
        let threshold = f64::from(radius).powi(2);
        Some(
            squared
                .iter()
                .filter(|&&distance| self.evaluator.test(f64::from(distance), threshold))
                .count(),
        )
    }
}

/// Optional per-enemy filter. Disabling it preserves the chosen ID and state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EnemyBuffFilter {
    pub enabled: bool,
    pub id: String,
    pub present: bool,
}

impl EnemyBuffFilter {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl Condition {
    pub fn matches(&self, observed: Option<f64>) -> Match {
        match observed.filter(|value| value.is_finite()) {
            Some(value) if self.evaluator.test(value, f64::from(self.value)) => Match::Yes,
            Some(_) => Match::No,
            None => Match::Unavailable,
        }
    }
    fn validate(&self) -> Result<(), (RuleField, String)> {
        if self.distance.enabled {
            if self.field != Field::OwnedEntityCount {
                return Err((
                    RuleField::Radius,
                    "Distance filters require an Owned Entity Count".into(),
                ));
            }
            if self.radius > 150 {
                return Err((RuleField::Radius, "Use a distance from 0 to 150".into()));
            }
        }
        if self.enemy_buff.enabled {
            if self.field != Field::NearbyEnemies {
                return Err((
                    RuleField::EnemyBuff,
                    "Enemy buffs require Nearby Enemies".into(),
                ));
            }
            if !valid_identifier(&self.enemy_buff.id) {
                return Err((
                    RuleField::EnemyBuff,
                    "Enter a valid enemy buff ID (1–128 letters, numbers, underscores or hyphens)"
                        .into(),
                ));
            }
        }
        if self.field == Field::Input {
            let input = self
                .input
                .as_ref()
                .ok_or((RuleField::Input, "Choose an input".into()))?;
            KeyBinding::parse_input(&input.key)
                .map_err(|error| (RuleField::Input, error.to_string()))?;
            input
                .validate()
                .map_err(|error| (RuleField::InputDuration, error.to_string()))?;
            if self.evaluator != Evaluator::Equal || self.value != 1 {
                return Err((
                    RuleField::Evaluator,
                    "Input states use a positive match".into(),
                ));
            }
        } else if self.input.is_some() {
            return Err((
                RuleField::Input,
                "Input settings require an Input condition".into(),
            ));
        }
        if !self.source_skill.is_empty()
            && (self.field != Field::BuffStacks || !valid_identifier(&self.source_skill))
        {
            return Err((
                RuleField::SourceSkill,
                "Select a valid source skill ID".into(),
            ));
        }
        if !self.entity_skill.is_empty()
            && (!self.field.is_owned_entity() || !valid_identifier(&self.entity_skill))
        {
            return Err((
                RuleField::EntitySkill,
                "Select a valid source skill ID".into(),
            ));
        }
        let minimum = if self.field == Field::WeaponSet { 1 } else { 0 };
        if !(minimum..=self.field.max()).contains(&self.value) {
            return Err((
                RuleField::Value,
                format!("Enter a value from {minimum} to {}", self.field.max()),
            ));
        }
        if self.field.is_boolean()
            && !matches!(self.evaluator, Evaluator::Equal | Evaluator::NotEqual)
        {
            return Err((
                RuleField::Evaluator,
                "Use equality for a present or absent condition".into(),
            ));
        }
        if self.field.uses_id()
            && (self.id.trim().is_empty()
                || self.id.chars().count() > 128
                || self.id.chars().any(char::is_control))
        {
            return Err((
                RuleField::Target,
                "Enter a valid name or ID (1–128 characters)".into(),
            ));
        }
        if (self.field.is_buff() || self.field.is_skill() || self.field == Field::OwnedEntityBuff)
            && !valid_identifier(&self.id)
        {
            return Err((
                RuleField::Target,
                "Internal IDs use letters, numbers, underscores or hyphens".into(),
            ));
        }
        if self.field == Field::AreaType
            && !matches!(self.id.as_str(), "combat area" | "hideout" | "town")
        {
            return Err((
                RuleField::Target,
                "Area type must be combat area, hideout or town".into(),
            ));
        }
        if self.field.is_nearby() && !(1..=150).contains(&self.radius) {
            return Err((RuleField::Radius, "Use a radius from 1 to 150".into()));
        }
        if self.field.is_nearby() && self.rarity > 3 {
            return Err((RuleField::Rarity, "Select a valid rarity".into()));
        }
        Ok(())
    }
}

pub(crate) fn valid_identifier(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleAction {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hold: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub input: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flask_slot: Option<u8>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub skill: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key: String,
    pub interval_ms: u32,
    #[serde(default, skip_serializing_if = "MovementGate::is_default")]
    pub movement: MovementGate,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MovementGate {
    pub enabled: bool,
    pub mode: MovementMode,
    pub min_run_ms: u32,
}

impl MovementGate {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MovementMode {
    #[default]
    Moving,
    NotMoving,
}

impl Default for RuleAction {
    fn default() -> Self {
        Self {
            hold: false,
            input: false,
            flask_slot: None,
            skill: "BloodRage".into(),
            key: "Ctrl+T".into(),
            interval_ms: 1_000,
            movement: MovementGate::default(),
        }
    }
}

impl RuleAction {
    pub fn binding(&self) -> io::Result<Option<KeyBinding>> {
        if self.input {
            return KeyBinding::parse_input(&self.key).map(Some);
        }
        if self.flask_slot.is_some() {
            return Ok(None);
        }
        skill_binding(&self.key, "Custom skill keybind").map(Some)
    }

    fn validate(&self, game: Game) -> Result<(), (RuleField, String)> {
        if self.hold && (self.input || self.flask_slot.is_some()) {
            return Err((
                RuleField::Skill,
                "Hold requires a channelling skill action".into(),
            ));
        }
        if self.input && self.flask_slot.is_some() {
            return Err((RuleField::Flask, "Choose one action type".into()));
        }
        if self
            .flask_slot
            .is_some_and(|slot| !(1..=MAX_FLASK_SLOT).contains(&slot))
        {
            return Err((RuleField::Flask, "Choose a flask slot from 1 to 5".into()));
        }
        if !self.input && self.flask_slot.is_none() && !valid_identifier(&self.skill) {
            return Err((RuleField::Skill, "Enter the action's exact skill ID".into()));
        }
        let min_interval = match game {
            Game::Poe1 => 1_000,
            Game::Poe2 => 300,
        };
        if !(min_interval..=300_000).contains(&self.interval_ms) {
            return Err((
                RuleField::Interval,
                format!("Minimum interval must be {min_interval}–300000 ms"),
            ));
        }
        if self.movement.min_run_ms == u32::MAX {
            return Err((
                RuleField::MovementDuration,
                "Enter a valid minimum run time in milliseconds".into(),
            ));
        }
        self.binding()
            .map_err(|error| (RuleField::Key, error.to_string()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
