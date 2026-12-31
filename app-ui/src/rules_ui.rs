//! Profile-owned Rules drafts and on-demand read-only inspector.
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};

use poe2_auto_flask::game::Game;
use poe2_auto_flask::input::{
    condition::{InputCondition, InputMode},
    monitor::InputCapture,
    KeyBinding,
};
use poe2_auto_flask::rule_runtime::{
    check_flask_keys, InspectionRequest, MovementState, OwnedBuffInspection, RuleInspection,
    SkillReadiness, KNOWN_WARCRIES,
};
use poe2_auto_flask::rules::{
    stack_buff_id, Branch, Condition, Evaluator, Field, Group, Match, MatchMode, MovementMode,
    Rule, RuleField, RuleFieldError, RuleSettings, FORTIFICATION_BUFF, MAX_CONDITIONS,
    MAX_FLASK_SLOT, MAX_GROUPS, MAX_RULES,
};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::skill_names::display as skill_label;
use crate::{
    status, status_error, AppWindow, CatalogEntry, DryRunGroup, DryRunRow, Editor, GameColors,
    RuleCatalog, RuleCondition, RuleGroup, RulePanel, RuleRow,
};

mod inspection;

const KNOWN_BUFFS: &[&str] = &[
    "bleeding",
    "bleeding_stack",
    "blood_rage",
    "chilled",
    "cold_damage_and_freeze",
    "corrupted_blood",
    "fire_damage_and_ignite",
    "focus",
    "frozen",
    "ground_ice_chill",
    "ground_lightning_shock",
    "herald_of_agony_stack",
    "ignited",
    "lightning_damage_and_shock",
    "molten_shell_shield",
    "mortal_call",
    "offering_defensive",
    "offering_spirit",
    "onslaught",
    "physical_damage_and_bleed",
    "poison",
    "quick_guard",
    "righteous_blades",
    "shocked",
];
const ENTITY_BUFFS: &[&str] = &["offering_defensive", "offering_spirit"];
const STACKABLE_BUFFS: &[&str] = &[
    "corrupted_blood",
    "endurance_charge",
    FORTIFICATION_BUFF,
    "frenzy_charge",
    "herald_of_agony_stack",
    "poison",
    "power_charge",
];
const STORED_USE_SKILLS: &[&str] = &["FlameDash"];
const KNOWN_SKILLS: &[&str] = &[
    "BladefallAltZ",
    "BloodRage",
    "BoneOffering",
    "Convocation",
    "Focus",
    "ImmortalCall",
    "MoltenShell",
    "QuickGuard",
    "SpiritOffering",
];
const AREA_TYPES: [&str; 3] = ["combat area", "hideout", "town"];
const OPERATORS: [&str; 6] = ["=", "≠", ">", "≥", "<", "≤"];

struct Kind {
    label: &'static str,
    fields: &'static [Field],
    modes: &'static [&'static str],
}

impl Kind {
    fn mode_label(&self, game: Game, mode: usize) -> &'static str {
        if game == Game::Poe2 && self.fields[mode] == Field::SkillUsesRemaining {
            "Cooldown Uses"
        } else {
            self.modes[mode]
        }
    }
}

const RECENT_ACTIONS: Kind = Kind {
    label: "Recent Actions",
    fields: &[Field::HitEnemyRecently],
    modes: &["Hit an Enemy"],
};

const KINDS: [Kind; 16] = [
    Kind {
        label: "Life",
        fields: &[Field::LifePercent, Field::Life],
        modes: &["Percent", "Points"],
    },
    Kind {
        label: "Mana",
        fields: &[Field::ManaPercent, Field::Mana],
        modes: &["Percent", "Points"],
    },
    Kind {
        label: "Shield",
        fields: &[Field::ShieldPercent, Field::Shield],
        modes: &["Percent", "Points"],
    },
    Kind {
        label: "Runic Ward",
        fields: &[Field::Ward, Field::WardPercent],
        modes: &["Points", "Percent"],
    },
    Kind {
        label: "Rage",
        fields: &[Field::Rage],
        modes: &[],
    },
    Kind {
        label: "Darkness",
        fields: &[Field::Darkness],
        modes: &[],
    },
    RECENT_ACTIONS,
    Kind {
        label: "Weapon Set",
        fields: &[Field::WeaponSet],
        modes: &[],
    },
    Kind {
        label: "Buff",
        fields: &[
            Field::PlayerBuff,
            Field::BuffSeconds,
            Field::BuffStacks,
            Field::BuffCopies,
        ],
        modes: &["Presence", "Time Left", "Stacks", "Instances"],
    },
    Kind {
        label: "Nearby Enemies",
        fields: &[Field::NearbyEnemies],
        modes: &[],
    },
    Kind {
        label: "Nearby Corpses",
        fields: &[Field::NearbyCorpses],
        modes: &[],
    },
    Kind {
        label: "Skill",
        fields: &[
            Field::SkillPresent,
            Field::SkillReady,
            Field::SkillUsesRemaining,
            Field::SkillCombo,
            Field::SkillAmmo,
            Field::SkillGlory,
            Field::SkillMonsterPower,
        ],
        modes: &[
            "Presence",
            "Readiness",
            "Uses Remaining",
            "Combo",
            "Ammo",
            "Glory",
            "Monster Power",
        ],
    },
    Kind {
        label: "Area",
        fields: &[Field::AreaType, Field::AreaName],
        modes: &["Type", "Name"],
    },
    Kind {
        label: "Owned Entity",
        fields: &[Field::OwnedEntityCount, Field::OwnedEntityBuff],
        modes: &["Count", "Buff"],
    },
    Kind {
        label: "Exerted Attacks",
        fields: &[Field::ExertedAttacks],
        modes: &[],
    },
    Kind {
        label: "Input",
        fields: &[Field::Input],
        modes: &[],
    },
];

fn presentation_field(field: Field) -> Field {
    if field == Field::OwnedBoneOffering {
        Field::OwnedEntityBuff
    } else {
        field
    }
}

fn visible_kinds(game: Game) -> impl Iterator<Item = (usize, &'static Kind)> {
    KINDS
        .iter()
        .enumerate()
        .filter(move |(_, kind)| kind.fields.iter().any(|field| field.supports(game)))
}

fn kind_for(field: Field) -> (usize, usize) {
    KINDS
        .iter()
        .enumerate()
        .find_map(|(kind, item)| {
            item.fields
                .iter()
                .position(|candidate| *candidate == presentation_field(field))
                .map(|mode| (kind, mode))
        })
        .expect("rule field has a corresponding editor control")
}

fn condition_id(condition: &Condition) -> &str {
    if condition.field == Field::OwnedBoneOffering {
        "offering_defensive"
    } else if condition.field == Field::BuffStacks {
        stack_buff_id(&condition.id)
    } else {
        &condition.id
    }
}

#[derive(Debug)]
pub(super) enum BindingOwner {
    Rule(u32),
    Preset(SharedString),
}

#[derive(Debug)]
struct PresetKeyConflict(String);

impl std::fmt::Display for PresetKeyConflict {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for PresetKeyConflict {}

pub(super) fn check_edited_binding(
    config: &crate::Config,
    owner: Option<&BindingOwner>,
) -> std::io::Result<()> {
    let Some(owner) = owner else {
        return Ok(());
    };
    let settings = &config.custom_rules;
    let rules: Vec<_> = settings
        .rules
        .iter()
        .filter(|rule| settings.enabled && rule.enabled)
        .flat_map(|rule| {
            rule.branches
                .iter()
                .enumerate()
                .filter_map(move |(index, entry)| {
                    entry
                        .action
                        .binding()
                        .ok()
                        .flatten()
                        .map(|key| (rule, index, key))
                })
        })
        .collect();
    let presets = config.poe1.skills.enabled_named_bindings()?;
    let message = |key: poe2_auto_flask::input::KeyBinding, other| {
        format!(
            "{} is already used by {other}. Change the keybind.",
            key.label()
        )
    };
    match owner {
        BindingOwner::Rule(id) => {
            for (rule, index, key) in rules.iter().copied().filter(|(rule, _, _)| rule.id == *id) {
                let other = presets
                    .iter()
                    .find(|(_, binding)| *binding == key)
                    .map(|(name, _)| *name)
                    .or_else(|| {
                        rules
                            .iter()
                            .find(|(other, _, binding)| other.id != *id && *binding == key)
                            .map(|(other, _, _)| other.name.as_str())
                    });
                if let Some(other) = other {
                    return Err(RuleFieldError::key_conflict(
                        rule,
                        index,
                        message(key, other),
                    ));
                }
            }
        }
        BindingOwner::Preset(name) => {
            if let Some((_, key)) = presets.iter().find(|(preset, _)| *preset == name.as_str()) {
                let other = presets
                    .iter()
                    .find(|(preset, binding)| *preset != name.as_str() && binding == key)
                    .map(|(preset, _)| *preset)
                    .or_else(|| {
                        rules
                            .iter()
                            .find(|(_, _, binding)| binding == key)
                            .map(|(other, _, _)| other.name.as_str())
                    });
                if let Some(other) = other {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        PresetKeyConflict(format!("{name} · {}", message(*key, other))),
                    ));
                }
            }
        }
    }
    Ok(())
}

pub(super) fn update_preset_error(editor: &Editor, ui: &AppWindow) {
    if !matches!(editor.binding_owner, Some(BindingOwner::Preset(_))) {
        return;
    }
    let message = editor
        .collect_draft(ui)
        .and_then(|draft| check_edited_binding(&draft, editor.binding_owner.as_ref()))
        .err()
        .filter(|error| preset_key_conflict(error).is_some())
        .map_or_else(SharedString::default, |error| error.to_string().into());
    ui.set_preset_key_error(message);
}

pub(super) fn preset_key_conflict(error: &std::io::Error) -> Option<&str> {
    Some(&error.get_ref()?.downcast_ref::<PresetKeyConflict>()?.0)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Selection {
    rule: Option<usize>,
    focus_name: bool,
    branch: usize,
    group: usize,
    condition: Option<usize>,
}

impl Selection {
    fn open(rule: usize, focus_name: bool) -> Self {
        Self {
            rule: Some(rule),
            focus_name,
            ..Self::default()
        }
    }

    fn branch(self, rules: &RuleSettings) -> Option<&Branch> {
        rules.rules.get(self.rule?)?.branches.get(self.branch)
    }

    fn branch_mut(self, rules: &mut RuleSettings) -> Option<&mut Branch> {
        rules
            .rules
            .get_mut(self.rule?)?
            .branches
            .get_mut(self.branch)
    }

    fn condition_mut(self, rules: &mut RuleSettings) -> Option<&mut Condition> {
        self.branch_mut(rules)?
            .groups
            .get_mut(self.group)?
            .conditions
            .get_mut(self.condition?)
    }
}

#[derive(Clone, Default)]
pub(super) struct Preview {
    state: Arc<PreviewState>,
    worker: Arc<Mutex<Option<inspection::Worker>>>,
}

#[derive(Default)]
pub(super) struct PreviewState {
    revision: AtomicU64,
    hidden: AtomicBool,
    history: Mutex<[CatalogHistory; 2]>,
    input: Mutex<Option<InputCapture>>,
    input_suspended: AtomicBool,
}

impl std::ops::Deref for Preview {
    type Target = PreviewState;
    fn deref(&self) -> &Self::Target {
        &self.state
    }
}

impl Preview {
    pub(super) fn set_input_open(&self, open: bool) {
        self.input_suspended.store(!open, Ordering::Release);
        if !open {
            if let Ok(mut input) = self.input.lock() {
                *input = None;
            }
        }
    }

    pub(super) fn set_visible(&self, visible: bool) {
        self.hidden.store(!visible, Ordering::Release);
        if !visible {
            self.invalidate();
            if let Ok(worker) = self.worker.lock() {
                if let Some(worker) = worker.as_ref() {
                    worker.clear();
                }
            }
        }
    }

    fn submit(&self, job: inspection::Job) -> std::io::Result<()> {
        let mut slot = self
            .worker
            .lock()
            .map_err(|_| std::io::Error::other("Inspection worker is unavailable"))?;
        if slot.is_none() {
            *slot = Some(inspection::Worker::new()?);
        }
        if let Some(worker) = slot.as_ref() {
            worker.submit(job);
        }
        Ok(())
    }
}

type CatalogHistory = BTreeMap<InspectionRequest, BTreeMap<String, String>>;

fn history_key(request: InspectionRequest) -> InspectionRequest {
    match request {
        InspectionRequest::BuffSkills => InspectionRequest::Skills,
        _ => request,
    }
}

impl PreviewState {
    pub(super) fn invalidate(&self) {
        self.revision.fetch_add(1, Ordering::Relaxed);
    }

    fn stale(&self, revision: u64) -> bool {
        self.hidden.load(Ordering::Acquire) || self.revision.load(Ordering::Relaxed) != revision
    }

    fn remember<'a>(
        &self,
        game: Game,
        request: InspectionRequest,
        names: impl IntoIterator<Item = &'a str>,
    ) {
        const LIMIT: usize = 1024;
        let request = history_key(request);
        let parent = match request {
            InspectionRequest::StackableBuffs => Some(InspectionRequest::Buffs),
            InspectionRequest::EntitySkills
            | InspectionRequest::StoredUseSkills
            | InspectionRequest::ComboSkills
            | InspectionRequest::AmmoSkills
            | InspectionRequest::GlorySkills
            | InspectionRequest::MonsterPowerSkills
            | InspectionRequest::Warcries => Some(InspectionRequest::Skills),
            _ => None,
        };
        let mut history = self.history.lock().unwrap();
        let history = &mut history[usize::from(game == Game::Poe2)];
        for name in names {
            let id = name.to_ascii_lowercase();
            for key in [Some(request), parent].into_iter().flatten() {
                let values = history.entry(key).or_default();
                if values.len() < LIMIT && !values.contains_key(&id) {
                    values.insert(id.clone(), name.to_owned());
                }
            }
        }
    }

    fn remembered(&self, game: Game, request: InspectionRequest) -> Vec<String> {
        self.history.lock().unwrap()[usize::from(game == Game::Poe2)]
            .get(&history_key(request))
            .into_iter()
            .flat_map(|values| values.values())
            .cloned()
            .collect()
    }
}

pub(super) fn refresh(editor: &Editor, ui: &AppWindow) {
    editor.rule_preview.invalidate();
    ui.set_dry_run_open(false);
    ui.set_rule_flask_slots(flask_slots(editor.game));
    ui.set_rule_error_field("".into());
    ui.set_preset_key_error("".into());
    feedback(ui, "", false);
    render(editor, ui);
}

pub(super) fn sync_input_preview(editor: &Editor, ui: &AppWindow) {
    let preview = &editor.rule_preview;
    let Ok(mut capture) = preview.input.lock() else {
        return;
    };
    let branch = editor
        .rule_selection
        .branch(&editor.edit.config.custom_rules);
    let pid = editor
        .backend_status
        .as_ref()
        .filter(|status| status.game == Some(editor.game))
        .and_then(|status| status.process_id);
    let mut bindings: Vec<_> = branch
        .into_iter()
        .flat_map(|branch| &branch.groups)
        .flat_map(|group| &group.conditions)
        .filter(|condition| condition.field == Field::Input)
        .filter_map(|condition| condition.input.as_ref())
        .filter_map(|input| KeyBinding::parse_input(&input.key).ok())
        .collect();
    bindings.sort_unstable();
    bindings.dedup();
    if ui.get_page() != 4
        || preview.input_suspended.load(Ordering::Acquire)
        || bindings.is_empty()
        || pid.is_none()
    {
        *capture = None;
        return;
    }
    let pid = pid.unwrap();
    if capture
        .as_ref()
        .is_none_or(|capture| !capture.is_healthy() || !capture.matches(pid, &bindings))
    {
        *capture = InputCapture::new(pid, bindings).ok();
    }
}

fn flask_slots(game: Game) -> ModelRc<SharedString> {
    match game {
        Game::Poe1 => strings((1..=MAX_FLASK_SLOT).map(|number| format!("Flask {number}"))),
        Game::Poe2 => strings(
            poe2_auto_flask::rule_runtime::POE2_FLASK_SLOT_NAMES
                .iter()
                .enumerate()
                .map(|(index, name)| format!("Flask {} · {name}", index + 1)),
        ),
    }
}

fn model<T: Clone + 'static>(values: impl IntoIterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(values.into_iter().collect::<Vec<_>>()))
}

fn strings(values: impl IntoIterator<Item = impl Into<SharedString>>) -> ModelRc<SharedString> {
    model(values.into_iter().map(Into::into))
}

fn number(value: u32) -> SharedString {
    if value == u32::MAX {
        SharedString::default()
    } else {
        value.to_string().into()
    }
}

fn evaluator_index(condition: &Condition) -> usize {
    if condition.field.is_boolean() && condition.value == 0 {
        return usize::from(condition.evaluator == Evaluator::Equal);
    }
    Evaluator::ALL
        .iter()
        .position(|candidate| *candidate == condition.evaluator)
        .unwrap_or_default()
}

fn boolean_labels(field: Field) -> (&'static str, &'static str) {
    match field {
        field if RECENT_ACTIONS.fields.contains(&field) => ("Yes", "No"),
        Field::Input => ("Matched", "Not Matched"),
        Field::SkillReady => ("Ready", "Not Ready"),
        Field::AreaName | Field::AreaType => ("Is", "Is Not"),
        _ => ("Present", "Absent"),
    }
}

fn suffix(field: Field) -> &'static str {
    match field {
        Field::LifePercent | Field::ManaPercent | Field::ShieldPercent | Field::WardPercent => "%",
        Field::BuffSeconds => "s",
        _ => "",
    }
}

fn condition_label(ui: &AppWindow, game: Game, condition: &Condition) -> String {
    if condition.field == Field::Input {
        return condition
            .input
            .as_ref()
            .map_or_else(|| "Input · Choose Input".into(), InputCondition::label);
    }
    let (kind, mode) = kind_for(condition.field);
    let kind = &KINDS[kind];
    let operator = evaluator_index(condition);
    let id = condition_id(condition);
    let id = if condition.field.is_skill() {
        skill_label(game, id).0
    } else {
        id.into()
    };
    let qualifier = if RECENT_ACTIONS.fields.contains(&condition.field) {
        format!(" · {}", kind.mode_label(game, mode))
    } else if id.is_empty() {
        String::new()
    } else {
        format!(" · {id}")
    };
    let source = if condition.field == Field::BuffStacks {
        &condition.source_skill
    } else {
        &condition.entity_skill
    };
    let qualifier = if source.is_empty() {
        qualifier
    } else {
        format!("{qualifier} · {}", skill_label(game, source).0)
    };
    if condition.field.is_boolean() {
        let (positive, negative) = boolean_labels(condition.field);
        let label = if operator == 0 { positive } else { negative };
        return format!("{}{qualifier} · {label}", kind.label);
    }
    let label = if condition.field.is_buff()
        || matches!(
            condition.field,
            Field::SkillUsesRemaining
                | Field::SkillCombo
                | Field::SkillAmmo
                | Field::SkillGlory
                | Field::SkillMonsterPower
        ) {
        kind.mode_label(game, mode)
    } else {
        kind.label
    };
    let rarity = if condition.field == Field::NearbyEnemies {
        ui.global::<GameColors>()
            .get_rarities()
            .row_data(usize::from(condition.rarity))
            .map_or_else(String::new, |name| format!(" · {name}"))
    } else {
        String::new()
    };
    let range = if condition.field.is_nearby() {
        format!(" · Within {}", condition.radius)
    } else if condition.field == Field::OwnedEntityCount && condition.distance.enabled {
        let index = Evaluator::ALL
            .iter()
            .position(|operator| *operator == condition.distance.evaluator)
            .unwrap_or(5);
        format!(" · Distance {} {}", OPERATORS[index], condition.radius)
    } else {
        String::new()
    };
    format!(
        "{label}{qualifier} {} {}{}{rarity}{range}{}",
        OPERATORS[operator],
        condition.value,
        suffix(condition.field),
        if condition.field == Field::NearbyEnemies && condition.enemy_buff.enabled {
            format!(
                " · {} · {}",
                if condition.enemy_buff.id.is_empty() {
                    "Choose Enemy Buff"
                } else {
                    &condition.enemy_buff.id
                },
                if condition.enemy_buff.present {
                    "Present"
                } else {
                    "Absent"
                }
            )
        } else {
            String::new()
        }
    )
}

fn id_kind(field: Field) -> i32 {
    match presentation_field(field) {
        field if field.is_buff() => 1,
        Field::OwnedEntityBuff => 2,
        field if field.is_skill() => 3,
        Field::AreaName => 4,
        _ => 0,
    }
}

fn match_mode(value: i32) -> MatchMode {
    if value == 1 {
        MatchMode::Any
    } else {
        MatchMode::All
    }
}

fn view_index(index: Option<usize>) -> i32 {
    index.map_or(-1, |value| value as i32)
}

fn render(editor: &Editor, ui: &AppWindow) {
    let rules = &editor.edit.config.custom_rules;
    let selection = editor.rule_selection;
    ui.set_active_rule_count(
        rules
            .rules
            .iter()
            .filter(|rule| rules.enabled && rule.enabled)
            .count() as i32,
    );
    ui.set_rule_rows(model(rules.rules.iter().map(|rule| {
        RuleRow {
            name: if rule.name.trim().is_empty() {
                "Unnamed Rule"
            } else {
                &rule.name
            }
            .into(),
            enabled: rules.enabled && rule.enabled,
        }
    })));
    let current_rule = selection.rule.and_then(|index| rules.rules.get(index));
    ui.set_rule_name(current_rule.map_or("", |rule| rule.name.as_str()).into());
    ui.set_rule_enabled(current_rule.is_some_and(|rule| rules.enabled && rule.enabled));
    let mut panel = RulePanel {
        rule_index: view_index(selection.rule),
        focus_name: selection.focus_name,
        group_index: selection.group as i32,
        condition_index: view_index(selection.condition),
        kinds: strings(visible_kinds(editor.game).map(|(_, kind)| {
            if kind.fields[0].supports(editor.game) {
                kind.label.to_string()
            } else {
                format!("{} · Unavailable", kind.label)
            }
        })),
        ..Default::default()
    };
    if let Some(rule) = current_rule {
        panel.blocks = strings((1..=rule.branches.len()).map(|i| format!("When/Then {i}")));
        panel.block_index = selection.branch as i32;
    }
    if let Some(branch) = selection.branch(rules) {
        panel.group_mode = i32::from(branch.mode == MatchMode::Any);
        panel.groups = model(branch.groups.iter().map(|group| RuleGroup {
            conditions: model(group.conditions.iter().map(|condition| RuleCondition {
                label: condition_label(ui, editor.game, condition).into(),
                gem: if condition.field.is_skill()
                    && !matches!(
                        condition.field,
                        Field::ExertedAttacks | Field::SkillMonsterPower
                    ) {
                    skill_label(editor.game, condition_id(condition)).1
                } else {
                    0
                },
            })),
            mode: i32::from(group.mode == MatchMode::Any),
        }));
        let (label, gem) = skill_label(editor.game, &branch.action.skill);
        panel.skill_label = label.as_ref().into();
        panel.skill_gem = gem;
        panel.key = branch.action.key.as_str().into();
        panel.flask_slot = i32::from(branch.action.flask_slot.unwrap_or(0));
        panel.input_action = branch.action.input;
        panel.hold = branch.action.hold;
        panel.channelled =
            ui.get_rule_channelled() && ui.get_rule_channel_skill() == branch.action.skill;
        let gate = &branch.action.movement;
        panel.movement_mode = match (gate.enabled, gate.mode) {
            (false, _) => 0,
            (true, MovementMode::Moving) => 1,
            (true, MovementMode::NotMoving) => 2,
        };
        ui.set_rule_run_duration(number(branch.action.movement.min_run_ms));
        ui.set_rule_interval(number(branch.action.interval_ms));
        if let Some(condition) = branch
            .groups
            .get(selection.group)
            .and_then(|group| group.conditions.get(selection.condition?))
        {
            let field = condition.field;
            let (kind, mode) = kind_for(field);
            panel.kind = visible_kinds(editor.game)
                .position(|(index, _)| index == kind)
                .map_or(-1, |index| index as i32);
            panel.mode = mode as i32;
            let kind = &KINDS[kind];
            let modes = kind.modes;
            // Keep the legacy instance-count option editable for existing rules.
            let modes = if (field.is_buff() && field != Field::BuffCopies)
                || (field.is_skill() && editor.game == Game::Poe1 && modes.len() >= 4)
            {
                &modes[..3]
            } else {
                modes
            };
            panel.modes = strings((0..modes.len()).map(|index| {
                let label = kind.mode_label(editor.game, index);
                if kind.fields[index].supports(editor.game) {
                    label.to_string()
                } else {
                    format!("{label} · Unavailable")
                }
            }));
            if field == Field::NearbyEnemies {
                panel.modes = strings(["Count", "Buff"]);
                panel.mode = i32::from(condition.enemy_buff.enabled);
            }
            panel.input_condition = field == Field::Input;
            if panel.input_condition {
                let input = condition.input.clone().unwrap_or_default();
                panel.modes = strings(InputMode::LABELS);
                panel.mode = InputMode::ALL
                    .iter()
                    .position(|mode| *mode == input.mode)
                    .unwrap_or_default() as i32;
                panel.input_key = input.key.as_str().into();
                panel.input_control =
                    KeyBinding::parse_input(&input.key).is_ok_and(KeyBinding::requires_control);
                panel.input_duration = input.mode.uses_duration();
                panel.input_pressed = input.mode == InputMode::Pressed;
                ui.set_rule_input_duration(if input.duration_ms == 0 {
                    "".into()
                } else {
                    number(input.duration_ms)
                });
            }
            panel.boolean_field = field.is_boolean();
            panel.weapon_set = field == Field::WeaponSet;
            panel.recent_action = RECENT_ACTIONS.fields.contains(&field);
            panel.wide_mode = panel.recent_action
                || field.is_skill()
                || (editor.game == Game::Poe2 && field.is_buff());
            let (positive, negative) = boolean_labels(field);
            panel.positive_label = positive.into();
            panel.negative_label = negative.into();
            panel.comparison = evaluator_index(condition) as i32;
            panel.area_type = field == Field::AreaType;
            let id = condition_id(condition);
            panel.area_index = AREA_TYPES
                .iter()
                .position(|&area| area == id)
                .unwrap_or_default() as i32;
            panel.id_kind = id_kind(field);
            let (label, gem) = if panel.id_kind == 3 {
                skill_label(editor.game, id)
            } else {
                (id.into(), 0)
            };
            panel.selected_label = label.as_ref().into();
            panel.selected_gem = gem;
            panel.is_owned_entity = field.is_owned_entity();
            panel.is_owned_count = field == Field::OwnedEntityCount;
            panel.distance_enabled = condition.distance.enabled;
            panel.distance_operator = Evaluator::ALL
                .iter()
                .position(|operator| *operator == condition.distance.evaluator)
                .unwrap_or(5) as i32;
            panel.buff_stacks = field == Field::BuffStacks;
            panel.is_exerted = field == Field::ExertedAttacks;
            panel.uses_remaining = field == Field::SkillUsesRemaining;
            panel.combo = field == Field::SkillCombo;
            panel.ammo = field == Field::SkillAmmo;
            panel.glory = field == Field::SkillGlory;
            panel.monster_power = field == Field::SkillMonsterPower;
            let source = if panel.buff_stacks {
                &condition.source_skill
            } else {
                &condition.entity_skill
            };
            let (label, gem) = skill_label(editor.game, source);
            panel.source_skill_label = label.as_ref().into();
            panel.source_skill_gem = gem;
            panel.is_nearby = field.is_nearby();
            panel.is_enemies = field == Field::NearbyEnemies;
            panel.rarity = i32::from(condition.rarity);
            panel.enemy_buff_enabled = condition.enemy_buff.enabled;
            panel.enemy_buff_id = condition.enemy_buff.id.as_str().into();
            panel.enemy_buff_state = if condition.enemy_buff.present { 0 } else { 1 };
            panel.suffix = suffix(field).into();
            ui.set_rule_value(number(condition.value));
            ui.set_rule_target_id(id.into());
            ui.set_rule_radius(
                if (condition.radius == 0 && field.is_nearby()) || condition.radius == u16::MAX {
                    "".into()
                } else {
                    condition.radius.to_string().into()
                },
            );
        }
    }
    ui.set_rule_panel(panel);
    sync_input_preview(editor, ui);
}

fn feedback(ui: &AppWindow, message: impl Into<SharedString>, is_error: bool) {
    let message = message.into();
    if is_error {
        ui.set_rule_error_message(message);
        ui.set_rule_feedback("".into());
    } else {
        ui.set_rule_error_message("".into());
        ui.set_rule_feedback(message);
    }
}

fn validation_issue(error: &std::io::Error) -> Option<&RuleFieldError> {
    error.get_ref()?.downcast_ref()
}

fn field_name(field: RuleField) -> &'static str {
    match field {
        RuleField::Input => "input",
        RuleField::InputDuration => "input-duration",
        RuleField::Name => "name",
        RuleField::Skill => "skill",
        RuleField::Flask => "flask",
        RuleField::Key => "key",
        RuleField::Interval => "interval",
        RuleField::MovementDuration => "movement-duration",
        RuleField::Target => "target",
        RuleField::EnemyBuff => "enemy-buff",
        RuleField::EntitySkill => "entity-skill",
        RuleField::SourceSkill => "source-skill",
        RuleField::Value => "value",
        RuleField::Evaluator => "evaluator",
        RuleField::Radius => "radius",
        RuleField::Rarity => "rarity",
    }
}

fn issue_rule<'a>(editor: &'a Editor, issue: &RuleFieldError) -> Option<&'a Rule> {
    editor
        .edit
        .config
        .custom_rules
        .rules
        .iter()
        .find(|rule| rule.id == issue.rule_id)
}

fn is_selected(editor: &Editor, issue: &RuleFieldError) -> bool {
    let cursor = editor.rule_selection;
    let rule = cursor
        .rule
        .and_then(|i| editor.edit.config.custom_rules.rules.get(i));
    rule.is_some_and(|rule| rule.id == issue.rule_id)
        && (issue.field == RuleField::Name || cursor.branch == issue.branch)
        && issue.condition.is_none_or(|(group, condition)| {
            cursor.group == group && cursor.condition == Some(condition)
        })
}

fn validation_message(editor: &Editor, error: &std::io::Error) -> String {
    let Some(issue) = validation_issue(error) else {
        return error.to_string();
    };
    let cursor = editor.rule_selection;
    let Some(rule) = cursor
        .rule
        .and_then(|i| editor.edit.config.custom_rules.rules.get(i))
        .filter(|rule| rule.id == issue.rule_id)
    else {
        return error.to_string();
    };

    let mut context = Vec::new();
    if rule.branches.len() > 1 && issue.field != RuleField::Name && cursor.branch != issue.branch {
        context.push(format!("When/Then {}", issue.branch + 1));
    }
    if let Some((group, condition)) = issue.condition {
        context.push(format!("Group {}", group + 1));
        context.push(format!("Condition {}", condition + 1));
    }
    context.push(issue.description().into());
    context.join(" · ")
}

fn awaits_input(editor: &Editor, ui: &AppWindow, issue: &RuleFieldError) -> bool {
    if is_selected(editor, issue) && ui.get_rule_error_field() == field_name(issue.field) {
        return false;
    }
    let Some(rule) = issue_rule(editor, issue) else {
        return false;
    };
    match issue.field {
        RuleField::Name => rule.name.trim().is_empty(),
        RuleField::Skill if editor.game == Game::Poe2 => rule
            .branches
            .get(issue.branch)
            .is_some_and(|branch| branch.action.skill.is_empty()),
        RuleField::Key if editor.game == Game::Poe2 => rule
            .branches
            .get(issue.branch)
            .is_some_and(|branch| branch.action.key.is_empty()),
        RuleField::Input => issue
            .condition
            .and_then(|(group, condition)| {
                rule.branches
                    .get(issue.branch)?
                    .groups
                    .get(group)?
                    .conditions
                    .get(condition)?
                    .input
                    .as_ref()
            })
            .is_none_or(|input| input.key.is_empty()),
        RuleField::EnemyBuff => issue
            .condition
            .and_then(|(group, condition)| {
                rule.branches
                    .get(issue.branch)?
                    .groups
                    .get(group)?
                    .conditions
                    .get(condition)
            })
            .is_some_and(|condition| condition.enemy_buff.id.trim().is_empty()),
        RuleField::Target => issue
            .condition
            .and_then(|(group, condition)| {
                rule.branches
                    .get(issue.branch)?
                    .groups
                    .get(group)?
                    .conditions
                    .get(condition)
            })
            .is_some_and(|condition| condition.id.trim().is_empty()),
        _ => false,
    }
}

pub(super) fn reveal_validation(
    editor: &mut Editor,
    ui: &AppWindow,
    error: &std::io::Error,
) -> bool {
    let Some(issue) = validation_issue(error) else {
        return false;
    };
    let Some(index) = editor
        .edit
        .config
        .custom_rules
        .rules
        .iter()
        .position(|rule| rule.id == issue.rule_id)
    else {
        return false;
    };
    if !is_selected(editor, issue) {
        let mut selection = Selection::open(index, issue.field == RuleField::Name);
        selection.branch = issue.branch;
        if let Some((group, condition)) = issue.condition {
            selection.group = group;
            selection.condition = Some(condition);
        }
        editor.rule_selection = selection;
        render(editor, ui);
    }
    ui.set_page(4);
    ui.set_rule_error_field(field_name(issue.field).into());
    ui.set_error_line("".into());
    feedback(ui, validation_message(editor, error), true);
    ui.invoke_reveal_rule_error();
    true
}

fn validate(editor: &Editor, ui: &AppWindow) {
    editor.rule_preview.invalidate();
    update_preset_error(editor, ui);
    let validation = editor.snapshot(ui).and_then(|draft| {
        ui.set_dirty_settings(draft != editor.saved_config);
        draft.validate_automation_key(editor.game, editor.store.settings().automation_key)
    });
    match validation {
        Err(error) => {
            ui.set_dirty_settings(true);
            let issue = validation_issue(&error);
            // Blank inputs are expected while building a rule. Validate them
            // explicitly on Save or Dry Run, and keep a revealed error in view.
            if issue.is_some_and(|issue| awaits_input(editor, ui, issue)) {
                ui.set_rule_error_field("".into());
                feedback(ui, "", false);
            } else {
                let field = issue
                    .filter(|issue| is_selected(editor, issue))
                    .map_or("", |issue| field_name(issue.field));
                ui.set_rule_error_field(field.into());
                feedback(ui, validation_message(editor, &error), true);
            }
        }
        Ok(()) => {
            ui.set_rule_error_field("".into());
            feedback(ui, "", false);
        }
    }
}

fn update_field(condition: &mut Condition, field: Field, keep_id: bool) {
    let id = if keep_id {
        condition_id(condition).to_owned()
    } else if field == Field::AreaType {
        AREA_TYPES[0].into()
    } else {
        String::new()
    };
    let value = match field {
        Field::LifePercent | Field::ManaPercent | Field::ShieldPercent | Field::WardPercent => 80,
        Field::Life | Field::Mana | Field::Shield => 100,
        _ => 1,
    };
    let evaluator = if field.is_boolean() || field == Field::WeaponSet {
        Evaluator::Equal
    } else {
        Evaluator::AtLeast
    };
    let entity_skill = if field.is_owned_entity() && condition.field.is_owned_entity() {
        std::mem::take(&mut condition.entity_skill)
    } else {
        String::new()
    };
    *condition = Condition {
        input: (field == Field::Input).then(InputCondition::default),
        field,
        evaluator,
        value,
        id,
        entity_skill,
        ..Default::default()
    };
}

fn next_id(draft: &RuleSettings, saved: &RuleSettings) -> u32 {
    // A pending deletion still owns its saved ID when the list is reordered.
    (1..)
        .find(|id| {
            draft
                .rules
                .iter()
                .chain(&saved.rules)
                .all(|rule| rule.id != *id)
        })
        .expect("bounded rule list")
}

fn save_rule_order(editor: &mut Editor, reordered: &[Rule]) -> std::io::Result<bool> {
    let saved = &editor.saved_config.custom_rules.rules;
    let order: Vec<_> = reordered
        .iter()
        .filter_map(|rule| saved.iter().position(|entry| entry.id == rule.id))
        .collect();
    if order.is_sorted() {
        return Ok(false);
    }

    // Reorder the saved rows visible in the draft. A pending deletion keeps
    // its saved slot, and a new row joins the saved order on its first Save.
    let mut slots = order.clone();
    slots.sort_unstable();
    let mut config = editor.saved_config.clone();
    for (slot, index) in slots.into_iter().zip(order) {
        config.custom_rules.rules[slot] = saved[index].clone();
    }
    let mut edit = editor.edit.clone();
    edit.config = config.clone();
    editor.store.save_edited(edit)?;

    let mut refreshed = editor
        .store
        .profile_for_edit(editor.game, &editor.edit.info.id)?;
    if refreshed.config != config || refreshed.info != editor.edit.info {
        return Err(std::io::Error::other(
            "Profile changed while saving rule order",
        ));
    }
    refreshed.config.clone_from(&editor.edit.config);
    editor.edit = refreshed;
    editor.saved_config = config;
    // Leave changes to settings and other profiles visible to the file poller.
    let filename = format!("{}.toml", editor.edit.info.id);
    let observed = &mut editor.observed_disk;
    let directory = editor.store.root().join("profiles");
    if let Some(entry) = observed
        .profiles
        .iter_mut()
        .find(|entry| entry.0 == filename)
    {
        if let Some((len, modified)) = crate::disk_file_state(&directory.join(&filename)) {
            *entry = (filename, len, modified);
        }
    }
    observed.profile_dir = crate::disk_file_state(&directory);
    Ok(true)
}

pub(super) fn bind(ui: &AppWindow, editor: &Rc<RefCell<Editor>>) {
    ui.set_input_names(strings(KeyBinding::input_names()));
    let weak = ui.as_weak();
    let state = editor.clone();
    ui.on_rule_page_changed(move || {
        if let Some(ui) = weak.upgrade() {
            if let Ok(editor) = state.try_borrow() {
                sync_input_preview(&editor, &ui);
            }
        }
    });
    ui.global::<RuleCatalog>().on_filter(|entries, query| {
        let query = query.trim().to_ascii_lowercase();
        if query.is_empty() {
            return entries;
        }
        model(entries.iter().filter(|entry| {
            entry.label.to_ascii_lowercase().contains(&query)
                || entry.id.to_ascii_lowercase().contains(&query)
        }))
    });

    let weak = ui.as_weak();
    let state = editor.clone();
    ui.on_rule_edit(move |attribute, value| {
        let Some(ui) = weak.upgrade() else { return };
        let mut editor = state.borrow_mut();
        let cursor = editor.rule_selection;
        let inspect_skill = attribute == "skill";
        let find_binding = editor.game == Game::Poe2 && inspect_skill;
        let draft = &mut editor.edit.config.custom_rules;
        let mut redraw = false;
        let mut key_owner = None;
        match attribute.as_str() {
            "name" => {
                let Some(rule) = cursor.rule.and_then(|index| draft.rules.get_mut(index)) else {
                    return;
                };
                rule.name = value.to_string();
            }
            "skill" | "key" | "interval" | "movement-duration" => {
                let Some(branch) = cursor.branch_mut(draft) else {
                    return;
                };
                match attribute.as_str() {
                    "skill" => {
                        if find_binding && !branch.action.skill.eq_ignore_ascii_case(value.trim()) {
                            branch.action.key.clear();
                        }
                        branch.action.hold = false;
                        ui.set_rule_channel_skill("".into());
                        ui.set_rule_channelled(false);
                        branch.action.skill = value.trim().to_owned();
                        redraw = true;
                    }
                    "key" => {
                        branch.action.key = value.to_string();
                        let mut panel = ui.get_rule_panel();
                        panel.key = value;
                        ui.set_rule_panel(panel);
                        key_owner = cursor
                            .rule
                            .and_then(|index| draft.rules.get(index))
                            .map(|rule| rule.id);
                    }
                    "movement-duration" => {
                        branch.action.movement.min_run_ms = value.parse().unwrap_or(u32::MAX);
                    }
                    _ => branch.action.interval_ms = value.parse().unwrap_or(u32::MAX),
                }
            }
            "id" | "value" | "radius" | "enemy-buff" | "entity-skill" | "source-skill"
            | "input-key" | "input-duration" => {
                let Some(condition) = cursor.condition_mut(draft) else {
                    return;
                };
                match attribute.as_str() {
                    "input-key" if condition.field == Field::Input => {
                        condition.input.get_or_insert_with(Default::default).key =
                            value.to_string();
                        redraw = true;
                    }
                    "input-duration" if condition.field == Field::Input => {
                        condition
                            .input
                            .get_or_insert_with(Default::default)
                            .duration_ms = if value.is_empty() {
                            0
                        } else {
                            value.parse().unwrap_or(u32::MAX)
                        };
                    }
                    "input-key" | "input-duration" => return,
                    "id" => {
                        condition.id = value.trim().to_owned();
                        condition.field = presentation_field(condition.field);
                        redraw = id_kind(condition.field) != 4;
                    }
                    "enemy-buff" if condition.field == Field::NearbyEnemies => {
                        condition.enemy_buff.id = value.trim().to_owned();
                        redraw = true;
                    }
                    "enemy-buff" => return,
                    "value" => condition.value = value.parse().unwrap_or(u32::MAX),
                    "entity-skill" if condition.field.is_owned_entity() => {
                        condition.entity_skill = value.trim().to_owned();
                        redraw = true;
                    }
                    "source-skill" if condition.field == Field::BuffStacks => {
                        condition.source_skill = value.trim().to_owned();
                        redraw = true;
                    }
                    "entity-skill" | "source-skill" => return,
                    _ => {
                        condition.radius = if condition.field == Field::OwnedEntityCount {
                            value.parse().unwrap_or(u16::MAX)
                        } else {
                            value.parse().unwrap_or(0)
                        }
                    }
                }
            }
            _ => return,
        }
        if let Some(rule) = key_owner {
            editor.binding_owner = Some(BindingOwner::Rule(rule));
            ui.set_preset_key_error("".into());
        }
        if redraw {
            render(&editor, &ui);
        }
        validate(&editor, &ui);
        if inspect_skill {
            inspect(&ui, &mut editor, InspectionRequest::SkillBinding);
        }
    });

    let weak = ui.as_weak();
    let state = editor.clone();
    ui.on_rule_target(move |action, index| {
        let Some(ui) = weak.upgrade() else { return };
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        let mut editor = state.borrow_mut();
        let mut cursor = editor.rule_selection;
        let Editor {
            saved_config, edit, ..
        } = &mut *editor;
        let saved = &saved_config.custom_rules;
        let draft = &mut edit.config.custom_rules;
        if index >= draft.rules.len() {
            return;
        }
        let mut key_owner = None;
        match action.as_str() {
            "open" | "rename" => cursor = Selection::open(index, action == "rename"),
            "toggle" => {
                // A legacy profile could store enabled rows behind a disabled
                // master switch. Enable only the row the user asked to enable.
                if !draft.enabled {
                    for rule in &mut draft.rules {
                        rule.enabled = false;
                    }
                    draft.enabled = true;
                }
                let rule = &mut draft.rules[index];
                rule.enabled = !rule.enabled;
                if rule.enabled {
                    key_owner = Some(rule.id);
                }
            }
            "delete" => {
                draft.rules.remove(index);
                cursor = Selection::default();
            }
            "duplicate" if draft.rules.len() < MAX_RULES => {
                let mut copy = draft.rules[index].clone();
                copy.id = next_id(draft, saved);
                copy.enabled = false;
                copy.name = format!("{} Copy", copy.name.chars().take(75).collect::<String>());
                let index = draft.rules.len();
                draft.rules.push(copy);
                cursor = Selection::open(index, false);
            }
            "duplicate" => {
                feedback(&ui, "Rule limit reached", true);
                return;
            }
            _ => return,
        }
        if let Some(rule) = key_owner {
            editor.binding_owner = Some(BindingOwner::Rule(rule));
            ui.set_preset_key_error("".into());
        }
        editor.rule_selection = cursor;
        render(&editor, &ui);
        validate(&editor, &ui);
        if matches!(action.as_str(), "open" | "rename" | "duplicate") {
            inspect(&ui, &mut editor, InspectionRequest::SkillBinding);
        }
    });

    let weak = ui.as_weak();
    let state = editor.clone();
    ui.on_move_rule(move |from, to| {
        let Some(ui) = weak.upgrade() else { return };
        let (Ok(from), Ok(to)) = (usize::try_from(from), usize::try_from(to)) else {
            return;
        };
        let mut editor = state.borrow_mut();
        let selected = editor.rule_selection.rule;
        let rules = &editor.edit.config.custom_rules.rules;
        if from == to || from >= rules.len() || to >= rules.len() {
            return;
        }
        let selected_id = selected
            .and_then(|index| rules.get(index))
            .map(|rule| rule.id);
        let mut reordered = rules.clone();
        let moved = reordered.remove(from);
        reordered.insert(to, moved);
        match save_rule_order(&mut editor, &reordered) {
            Ok(true) => status(&ui, ""),
            Ok(false) => (),
            Err(error) => {
                status_error(&ui, format!("Could not save rule order: {error}"));
                return;
            }
        }
        editor.rule_selection.rule =
            selected_id.and_then(|id| reordered.iter().position(|rule| rule.id == id));
        editor.edit.config.custom_rules.rules = reordered;
        render(&editor, &ui);
        validate(&editor, &ui);
    });

    let weak = ui.as_weak();
    let state = editor.clone();
    ui.on_rule_condition(move |group, condition| {
        let Some(ui) = weak.upgrade() else { return };
        let mut editor = state.borrow_mut();
        let mut cursor = editor.rule_selection;
        let Some(branch) = cursor.branch(&editor.edit.config.custom_rules) else {
            return;
        };
        let (Ok(group), Ok(condition)) = (usize::try_from(group), usize::try_from(condition))
        else {
            return;
        };
        if !branch
            .groups
            .get(group)
            .is_some_and(|item| condition < item.conditions.len())
        {
            return;
        }
        cursor.condition = if group == cursor.group && cursor.condition == Some(condition) {
            None
        } else {
            Some(condition)
        };
        cursor.group = group;
        editor.rule_selection = cursor;
        render(&editor, &ui);
        validate(&editor, &ui);
    });

    let weak = ui.as_weak();
    let state = editor.clone();
    ui.on_rule_group(move |action, index, value| {
        let Some(ui) = weak.upgrade() else { return };
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        let mut editor = state.borrow_mut();
        let mut cursor = editor.rule_selection;
        let Some(branch) = cursor.branch_mut(&mut editor.edit.config.custom_rules) else {
            return;
        };
        if index >= branch.groups.len() {
            return;
        }
        match action.as_str() {
            "mode" => branch.groups[index].mode = match_mode(value),
            "add-condition" if branch.groups[index].conditions.len() < MAX_CONDITIONS => {
                let group = &mut branch.groups[index];
                cursor.group = index;
                cursor.condition = Some(group.conditions.len());
                group.conditions.push(Condition::default());
            }
            "remove" if branch.groups.len() > 1 => {
                branch.groups.remove(index);
                if cursor.group == index {
                    cursor.condition = None;
                }
                if cursor.group > index {
                    cursor.group -= 1;
                }
                cursor.group = cursor.group.min(branch.groups.len() - 1);
            }
            _ => {
                feedback(&ui, "Group or condition limit reached", true);
                return;
            }
        }
        editor.rule_selection = cursor;
        render(&editor, &ui);
        validate(&editor, &ui);
    });

    let weak = ui.as_weak();
    let state = editor.clone();
    ui.on_rule_select(move |selector, index| {
        let Some(ui) = weak.upgrade() else { return };
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        let mut editor = state.borrow_mut();
        let mut cursor = editor.rule_selection;
        let game = editor.game;
        let draft = &mut editor.edit.config.custom_rules;
        match selector.as_str() {
            "block"
                if cursor
                    .rule
                    .and_then(|rule| draft.rules.get(rule))
                    .is_some_and(|rule| index < rule.branches.len()) =>
            {
                cursor.branch = index;
                cursor.group = 0;
                cursor.condition = Some(0);
            }
            "branch-mode" => {
                if let Some(branch) = cursor.branch_mut(draft) {
                    branch.mode = match_mode(index as i32);
                }
            }
            "hold" if index < 2 => {
                if let Some(branch) = cursor.branch_mut(draft) {
                    branch.action.hold = index == 1
                        && !branch.action.input
                        && branch.action.flask_slot.is_none()
                        && ui.get_rule_channelled()
                        && ui.get_rule_channel_skill() == branch.action.skill;
                }
            }
            "action-type" if index < 3 => {
                if let Some(branch) = cursor.branch_mut(draft) {
                    branch.action.hold = false;
                    branch.action.input = index == 2;
                    if index != 1 {
                        branch.action.flask_slot = None;
                    } else {
                        branch.action.flask_slot.get_or_insert(1);
                    }
                    if let Some(rule) = cursor.rule.and_then(|index| draft.rules.get(index)) {
                        editor.binding_owner = Some(BindingOwner::Rule(rule.id));
                    }
                }
            }
            "flask-slot" if index < ui.get_rule_flask_slots().row_count() => {
                if let Some(branch) = cursor.branch_mut(draft) {
                    branch.action.flask_slot = Some(index as u8 + 1);
                }
            }
            "movement-mode" if index < 3 => {
                if let Some(branch) = cursor.branch_mut(draft) {
                    let gate = &mut branch.action.movement;
                    gate.enabled = index != 0;
                    match index {
                        1 => gate.mode = MovementMode::Moving,
                        2 => gate.mode = MovementMode::NotMoving,
                        _ => {}
                    }
                    if index != 1 && gate.min_run_ms == u32::MAX {
                        gate.min_run_ms = 0;
                    }
                }
            }
            _ => {
                let Some(condition) = cursor.condition_mut(draft) else {
                    return;
                };
                match selector.as_str() {
                    "field" => {
                        if let Some((kind_index, kind)) = visible_kinds(game).nth(index) {
                            if kind_for(condition.field).0 != kind_index {
                                update_field(condition, kind.fields[0], false);
                                ui.set_rule_error_field("".into());
                            }
                        }
                    }
                    "mode" if condition.field == Field::Input => {
                        let Some(&mode) = InputMode::ALL.get(index) else {
                            return;
                        };
                        let input = condition.input.get_or_insert_with(Default::default);
                        input.mode = mode;
                        input.duration_ms = if mode == InputMode::Held { 500 } else { 0 };
                    }
                    "mode" if condition.field == Field::NearbyEnemies && index <= 1 => {
                        condition.enemy_buff.enabled = index == 1;
                    }
                    "mode" => {
                        let kind = &KINDS[kind_for(condition.field).0];
                        if let Some(&field) = kind.fields.get(index) {
                            if field != presentation_field(condition.field) {
                                let keep_id = kind
                                    .fields
                                    .iter()
                                    .all(|field| field.is_buff() || field.is_skill());
                                update_field(condition, field, keep_id);
                                if !keep_id {
                                    ui.set_rule_error_field("".into());
                                }
                            }
                        }
                    }
                    "evaluator" => {
                        if let Some(&operator) = Evaluator::ALL.get(index) {
                            condition.evaluator = operator;
                            if condition.field.is_boolean() {
                                condition.value = 1;
                            }
                        }
                    }
                    "enemy-buff-state" if condition.field == Field::NearbyEnemies && index <= 1 => {
                        condition.enemy_buff.present = index == 0
                    }
                    "distance-enabled" if condition.field == Field::OwnedEntityCount => {
                        condition.distance.enabled = index != 0
                    }
                    "distance-operator" if condition.field == Field::OwnedEntityCount => {
                        let Some(operator) = Evaluator::ALL.get(index) else {
                            return;
                        };
                        condition.distance.evaluator = *operator;
                    }
                    "rarity" if index <= 3 => condition.rarity = index as u8,
                    "area-type" => {
                        if let Some(&area) = AREA_TYPES.get(index) {
                            condition.id = area.into();
                        }
                    }
                    _ => return,
                }
            }
        }
        editor.rule_selection = cursor;
        render(&editor, &ui);
        validate(&editor, &ui);
    });

    let weak = ui.as_weak();
    let state = editor.clone();
    ui.on_rule_command(move |command| {
        let Some(ui) = weak.upgrade() else { return };
        let request = match command.as_str() {
            "test" => Some(InspectionRequest::DryRun),
            "flasks" => Some(InspectionRequest::Flasks),
            "weapon-sets" => Some(InspectionRequest::WeaponSets),
            "buffs" => Some(InspectionRequest::Buffs),
            "stackable-buffs" => Some(InspectionRequest::StackableBuffs),
            "entity-buffs" => Some(InspectionRequest::EntityBuffs),
            "enemy-buffs" => Some(InspectionRequest::EnemyBuffs),
            "entity-skills" => Some(InspectionRequest::EntitySkills),
            "buff-skills" => Some(InspectionRequest::BuffSkills),
            "skills" => Some(InspectionRequest::Skills),
            "stored-use-skills" => Some(InspectionRequest::StoredUseSkills),
            "combo-skills" => Some(InspectionRequest::ComboSkills),
            "ammo-skills" => Some(InspectionRequest::AmmoSkills),
            "glory-skills" => Some(InspectionRequest::GlorySkills),
            "monster-power-skills" => Some(InspectionRequest::MonsterPowerSkills),
            "warcries" => Some(InspectionRequest::Warcries),
            _ => None,
        };
        if let Some(request) = request {
            inspect(&ui, &mut state.borrow_mut(), request);
            return;
        }
        let mut editor = state.borrow_mut();
        let game = editor.game;
        let mut cursor = editor.rule_selection;
        let Editor {
            saved_config, edit, ..
        } = &mut *editor;
        let saved = &saved_config.custom_rules;
        let draft = &mut edit.config.custom_rules;
        match command.as_str() {
            "back" => cursor = Selection::default(),
            "new-rule" if draft.rules.len() < MAX_RULES => {
                let index = draft.rules.len();
                let mut rule = Rule::new(next_id(draft, saved));
                rule.name.clear();
                if game == Game::Poe2 {
                    let action = &mut rule.branches[0].action;
                    action.skill.clear();
                    action.key.clear();
                }
                draft.rules.push(rule);
                cursor = Selection::open(index, true);
                cursor.condition = Some(0);
            }
            "new-group" => {
                let Some(branch) = cursor.branch_mut(draft) else {
                    return;
                };
                if branch.groups.len() >= MAX_GROUPS {
                    feedback(&ui, "Group limit reached", true);
                    return;
                }
                cursor.group = branch.groups.len();
                cursor.condition = Some(0);
                branch.groups.push(Group::default());
            }
            "remove-condition" => {
                let Some(branch) = cursor.branch_mut(draft) else {
                    return;
                };
                let group = &mut branch.groups[cursor.group];
                if let Some(index) = cursor.condition.filter(|_| group.conditions.len() > 1) {
                    group.conditions.remove(index);
                    cursor.condition = None;
                }
            }
            "collapse-condition" => cursor.condition = None,
            _ => {
                feedback(&ui, "Rule limit reached", true);
                return;
            }
        }
        editor.rule_selection = cursor;
        render(&editor, &ui);
        validate(&editor, &ui);
    });
}

fn picker_entries(
    game: Game,
    request: InspectionRequest,
    observed: Option<&[String]>,
    seen: &[String],
    hotbar: &[String],
) -> ModelRc<CatalogEntry> {
    let skills = matches!(
        request,
        InspectionRequest::Skills
            | InspectionRequest::EntitySkills
            | InspectionRequest::BuffSkills
            | InspectionRequest::Warcries
            | InspectionRequest::StoredUseSkills
            | InspectionRequest::ComboSkills
            | InspectionRequest::AmmoSkills
            | InspectionRequest::GlorySkills
            | InspectionRequest::MonsterPowerSkills
    );
    let offline_skills: Vec<_>;
    let known = match request {
        InspectionRequest::Skills if game == Game::Poe1 => KNOWN_SKILLS,
        InspectionRequest::Skills => {
            offline_skills = crate::skill_names::poe2_ids().collect();
            &offline_skills
        }
        InspectionRequest::Buffs if game == Game::Poe1 => KNOWN_BUFFS,
        InspectionRequest::StackableBuffs if game == Game::Poe1 => STACKABLE_BUFFS,
        InspectionRequest::StackableBuffs => {
            &["endurance_charge", "frenzy_charge", "power_charge", "rage"]
        }
        InspectionRequest::EntityBuffs if game == Game::Poe1 => ENTITY_BUFFS,
        InspectionRequest::Warcries if game == Game::Poe1 && observed.is_none() => KNOWN_WARCRIES,
        InspectionRequest::StoredUseSkills if game == Game::Poe1 && observed.is_none() => {
            STORED_USE_SKILLS
        }
        _ => &[],
    };
    let observed = observed.unwrap_or_default();
    let same_entry = |left: &str, right: &str| {
        left.eq_ignore_ascii_case(right)
            || (skills
                && skill_label(game, left)
                    .0
                    .eq_ignore_ascii_case(&skill_label(game, right).0))
    };
    let entry = |id: &str, observed, seen| {
        let (label, gem) = if skills {
            skill_label(game, id)
        } else {
            (id.into(), 0)
        };
        CatalogEntry {
            id: id.into(),
            label: label.as_ref().into(),
            gem,
            observed,
            seen,
            hotbar: game == Game::Poe2
                && skills
                && observed
                && hotbar.iter().any(|skill| skill.eq_ignore_ascii_case(id)),
        }
    };
    let mut live: Vec<_> = observed.iter().map(|id| entry(id, true, false)).collect();
    live.sort_unstable_by(|a, b| {
        b.hotbar
            .cmp(&a.hotbar)
            .then_with(|| a.label.cmp(&b.label))
            .then_with(|| a.id.cmp(&b.id))
    });
    let seen = if matches!(
        request,
        InspectionRequest::ComboSkills
            | InspectionRequest::AmmoSkills
            | InspectionRequest::GlorySkills
            | InspectionRequest::MonsterPowerSkills
    ) {
        &[][..]
    } else {
        seen
    };
    let mut cached: Vec<_> = seen
        .iter()
        .filter(|id| !observed.iter().any(|item| same_entry(item, id)))
        .map(|id| entry(id, false, true))
        .collect();
    cached.sort_unstable_by(|a, b| a.label.cmp(&b.label).then_with(|| a.id.cmp(&b.id)));
    live.extend(cached);
    let known = known
        .iter()
        .filter(|id| !observed.iter().chain(seen).any(|seen| same_entry(seen, id)));
    live.extend(known.map(|id| entry(id, false, false)));
    if matches!(
        request,
        InspectionRequest::EntitySkills | InspectionRequest::BuffSkills
    ) {
        live.insert(
            0,
            CatalogEntry {
                label: if request == InspectionRequest::EntitySkills {
                    "Any Owned Entity"
                } else {
                    "Any Source"
                }
                .into(),
                ..Default::default()
            },
        );
    }
    model(live)
}

fn set_catalog(
    ui: &AppWindow,
    game: Game,
    request: InspectionRequest,
    observed: Option<&[String]>,
    seen: &[String],
    hotbar: &[String],
) {
    let entries = picker_entries(game, request, observed, seen, hotbar);
    match request {
        InspectionRequest::Skills => ui.set_rule_skills(entries),
        InspectionRequest::Buffs => ui.set_rule_buffs(entries),
        InspectionRequest::StackableBuffs => ui.set_rule_stackable_buffs(entries),
        InspectionRequest::EntityBuffs => ui.set_rule_entity_buffs(entries),
        InspectionRequest::EnemyBuffs => ui.set_rule_enemy_buffs(entries),
        InspectionRequest::EntitySkills => ui.set_rule_entity_skills(entries),
        InspectionRequest::BuffSkills => ui.set_rule_buff_skills(entries),
        InspectionRequest::Warcries => ui.set_rule_warcries(entries),
        InspectionRequest::StoredUseSkills => ui.set_rule_stored_use_skills(entries),
        InspectionRequest::ComboSkills => ui.set_rule_combo_skills(entries),
        InspectionRequest::AmmoSkills => ui.set_rule_ammo_skills(entries),
        InspectionRequest::GlorySkills => ui.set_rule_glory_skills(entries),
        InspectionRequest::MonsterPowerSkills => ui.set_rule_monster_power_skills(entries),
        InspectionRequest::DryRun
        | InspectionRequest::Flasks
        | InspectionRequest::WeaponSets
        | InspectionRequest::SkillBinding => {}
    }
}

fn inspect(ui: &AppWindow, state: &mut Editor, request: InspectionRequest) {
    let Some(mut branch) = state
        .rule_selection
        .branch(&state.edit.config.custom_rules)
        .cloned()
    else {
        return;
    };
    if request == InspectionRequest::EnemyBuffs {
        let Some(condition) = state.rule_selection.condition.and_then(|index| {
            branch
                .groups
                .get(state.rule_selection.group)?
                .conditions
                .get(index)
                .cloned()
        }) else {
            return;
        };
        branch.groups = vec![poe2_auto_flask::rules::Group {
            mode: poe2_auto_flask::rules::MatchMode::All,
            conditions: vec![condition],
        }];
    }
    let game = state.game;
    let preview = state.rule_preview.clone();
    let status = state
        .backend_status
        .as_ref()
        .filter(|s| s.game == Some(game))
        .map(|s| (s.process_id, s.seen_buffs.clone()));
    if request == InspectionRequest::DryRun {
        if let Err(error) = state.snapshot(ui).and_then(|draft| {
            draft.validate_automation_key(game, state.store.settings().automation_key)?;
            check_flask_keys(game, &draft.custom_rules)
        }) {
            if !reveal_validation(state, ui, &error) {
                feedback(ui, error.to_string(), true);
            }
            return;
        }
        ui.set_rule_error_field("".into());
    } else {
        if matches!(
            request,
            InspectionRequest::Buffs | InspectionRequest::StackableBuffs
        ) {
            if let Some((_, buffs)) = &status {
                preview.remember(game, InspectionRequest::Buffs, buffs.names(false));
                preview.remember(game, InspectionRequest::StackableBuffs, buffs.names(true));
            }
        }
        if request == InspectionRequest::WeaponSets {
            ui.set_rule_third_weapon_set(false);
        } else if !matches!(
            request,
            InspectionRequest::Flasks | InspectionRequest::SkillBinding
        ) {
            set_catalog(
                ui,
                game,
                request,
                None,
                &preview.remembered(game, request),
                &[],
            );
        }
    }
    let Some(pid) = status.and_then(|(pid, _)| pid) else {
        if request == InspectionRequest::DryRun {
            let message = "Validation passed. Connect to the game for live readings.";
            feedback(ui, message, false);
            dry_run_message(ui, message);
        } else if request == InspectionRequest::Flasks {
            ui.set_rule_flask_slots(flask_slots(game));
        }
        return;
    };
    sync_input_preview(state, ui);
    let input = preview
        .input
        .lock()
        .ok()
        .and_then(|capture| capture.as_ref()?.diagnostic());
    preview.invalidate();
    let revision = preview.revision.load(Ordering::Relaxed);
    if request == InspectionRequest::DryRun {
        feedback(ui, "Reading game state…", false);
    }
    let result = preview.submit(inspection::Job {
        game,
        pid,
        branch,
        request,
        revision,
        input,
        preview: Arc::clone(&preview.state),
        ui: ui.as_weak(),
    });
    if let Err(error) = result {
        feedback(ui, error.to_string(), true);
    }
}

fn show_result(
    ui: &AppWindow,
    game: Game,
    request: InspectionRequest,
    branch: Branch,
    value: std::io::Result<RuleInspection>,
    seen: &[String],
) {
    match value {
        Ok(RuleInspection::SkillBinding {
            binding,
            channelled,
        }) => {
            ui.set_rule_channel_skill(branch.action.skill.as_str().into());
            ui.set_rule_channelled(channelled == Some(true));
            let mut panel = ui.get_rule_panel();
            panel.channelled = channelled == Some(true);
            ui.set_rule_panel(panel);
            if game == Game::Poe2 {
                if let Some(key) = binding.filter(|_| branch.action.key.is_empty()) {
                    ui.invoke_rule_edit("key".into(), key.label().into());
                }
            }
        }
        Ok(RuleInspection::Buffs(observed)) => {
            set_catalog(ui, game, request, observed.as_deref(), seen, &[]);
        }
        Ok(RuleInspection::Skills { observed, hotbar }) => {
            set_catalog(ui, game, request, observed.as_deref(), seen, &hotbar);
        }
        Ok(RuleInspection::ThirdWeaponSet(confirmed)) => {
            ui.set_rule_third_weapon_set(game == Game::Poe2 && confirmed);
        }
        Ok(RuleInspection::Flasks(labels)) => {
            ui.set_rule_flask_slots(labels.map_or_else(|| flask_slots(game), strings));
        }
        Ok(RuleInspection::DryRun {
            conditions,
            outcome,
            readiness,
            channelled,
            movement,
            flask,
            deployments,
            counters,
            skill_bar,
            skill_key,
            nearby,
            entity_buffs,
        }) => {
            let (mut action, ready) = if branch.action.input {
                (format!("Input · {}", branch.action.key), true)
            } else if let Some(flask) = flask {
                let mut action = format!("Use {} · {}", flask.label, flask.status);
                if let Some(binding) = flask.binding {
                    action.push_str(&format!("\nGame binding  {}", binding.label()));
                }
                if let Some(charges) = flask.charges {
                    action.push_str(&format!("\nCharges  {charges}"));
                    if let Some(cost) = flask.cost {
                        action.push_str(&format!(" available · {cost} per use"));
                    }
                }
                (action, flask.ready)
            } else {
                let status = match readiness {
                    Some(SkillReadiness::Usable) => "Ready",
                    Some(SkillReadiness::NotUsable) => "Not ready",
                    Some(SkillReadiness::NotFound) => "Skill missing on this character",
                    Some(SkillReadiness::Ambiguous) => "Multiple skills share this ID",
                    None => "Readiness unavailable",
                };
                let (label, _) = skill_label(game, &branch.action.skill);
                let mut action = format!("Cast {label} · {status}\nKeybind  {}", branch.action.key);
                let key_ready = if game == Game::Poe2 {
                    match skill_key {
                        Some(ref key) if key.matches => true,
                        Some(key) if key.suggested.is_some() => {
                            if let Some(suggestion) = key.suggested {
                                action.push_str(&format!("\nHotbar key  {}", suggestion.label()));
                            }
                            false
                        }
                        _ => {
                            action.push_str("\nHotbar key unavailable");
                            false
                        }
                    }
                } else {
                    true
                };
                (
                    action,
                    readiness == Some(SkillReadiness::Usable) && key_ready,
                )
            };
            ui.set_rule_channel_skill(branch.action.skill.as_str().into());
            ui.set_rule_channelled(channelled == Some(true));
            let mut panel = ui.get_rule_panel();
            panel.channelled = channelled == Some(true);
            ui.set_rule_panel(panel);
            if !branch.action.input && branch.action.flask_slot.is_none() && !branch.action.hold {
                action.push_str("\nInput Mode · Press");
            }
            if branch.action.hold {
                action.push_str(if channelled == Some(true) {
                    "\nHold · While conditions match · 30s maximum"
                } else {
                    "\nHold · Channel detection unavailable or unsupported"
                });
            }
            let ready = ready && (!branch.action.hold || channelled == Some(true));
            let movement_result = movement.as_ref().map_or(Match::Yes, |check| check.outcome);
            if let Some(check) = movement {
                let gate = branch.action.movement;
                let requirement = match gate.mode {
                    MovementMode::NotMoving => "Idle".into(),
                    MovementMode::Moving if gate.min_run_ms == 0 => "Running".into(),
                    MovementMode::Moving => format!("Running for {} ms", gate.min_run_ms),
                };
                let observation = match check.state {
                    Some(MovementState::Running)
                        if gate.min_run_ms > 0 && gate.mode == MovementMode::Moving =>
                    {
                        "running, duration tracked during automation"
                    }
                    Some(MovementState::Running) => "running",
                    Some(MovementState::Idle) => "idle",
                    Some(MovementState::SprintEnding) => "ending sprint",
                    Some(MovementState::NotRunning) => "not running",
                    Some(MovementState::Other) => "other animation in progress",
                    None => "animation unavailable",
                };
                let (result, _) = dry_run_match(check.outcome);
                action.push_str(&format!(
                    "\nMovement · {requirement} · {result} ({observation})"
                ));
            }
            let summary = match (outcome, movement_result, ready) {
                (Match::Yes, Match::No, _) => "Conditions match · Movement requirement not met",
                (Match::Yes, Match::Unavailable, _) => "Conditions match · Movement unavailable",
                (Match::Yes, Match::Yes, true) => "Conditions match · Action ready",
                (Match::Yes, Match::Yes, false) => "Conditions match · Action unavailable",
                (Match::No, _, _) => "Conditions do not match",
                (Match::Unavailable, _, _) => "Required observation unavailable",
            };
            let mut report = format!(
                "Dry Run · {} · {}\n{summary}\n\nAction\n{action}",
                game.name(),
                ui.get_rule_name()
            );
            let groups = branch
                .groups
                .iter()
                .zip(conditions)
                .enumerate()
                .map(|(i, (group, values))| {
                    let (result, state) = dry_run_match(
                        group.mode.fold(
                            group
                                .conditions
                                .iter()
                                .zip(&values)
                                .map(|(condition, value)| condition.matches(*value)),
                        ),
                    );
                    let rows: Vec<_> = group
                        .conditions
                        .iter()
                        .zip(values)
                        .enumerate()
                        .map(|(index, (condition, value))| {
                            let (result, state) = dry_run_match(condition.matches(value));
                            let skill_readiness = condition.field == Field::SkillReady;
                            let label = if skill_readiness {
                                let (skill, _) = skill_label(game, &condition.id);
                                let expected = if evaluator_index(condition) == 0 {
                                    "Ready"
                                } else {
                                    "Not Ready"
                                };
                                format!("Skill · {skill} · Expected {expected}")
                            } else {
                                condition_label(ui, game, condition)
                            };
                            DryRunRow {
                                label: format!("{}  {label}", index + 1).into(),
                                observed: value.map_or_else(
                                    || {
                                        if skill_readiness {
                                            "Observed  Unavailable".into()
                                        } else {
                                            SharedString::default()
                                        }
                                    },
                                    |value| {
                                        let reading = if condition.field.is_boolean() {
                                            let (positive, negative) =
                                                boolean_labels(condition.field);
                                            if value == 0.0 {
                                                negative.into()
                                            } else {
                                                positive.into()
                                            }
                                        } else if value.fract() == 0.0 {
                                            format!("{value:.0}{}", suffix(condition.field))
                                        } else {
                                            format!("{value:.2}{}", suffix(condition.field))
                                        };
                                        format!("Observed  {reading}").into()
                                    },
                                ),
                                result: result.into(),
                                state,
                            }
                        })
                        .collect();
                    let mode = if group.mode == MatchMode::All {
                        "All"
                    } else {
                        "Any"
                    };
                    let label = format!("Group {} · {mode}", i + 1);
                    report.push_str(&format!("\n\n{label} · {result}"));
                    for row in &rows {
                        report.push_str(&format!("\n{} · {}", row.result, row.label));
                        if !row.observed.is_empty() {
                            report.push_str(&format!(" · {}", row.observed));
                        }
                    }
                    DryRunGroup {
                        label: label.into(),
                        result: result.into(),
                        state,
                        rows: model(rows),
                    }
                })
                .collect::<Vec<_>>();
            let diagnostics = [
                deployments,
                counters,
                skill_bar,
                nearby,
                entity_buff_report(game, &entity_buffs),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n\n");
            if !diagnostics.is_empty() {
                report.push_str(&format!("\n\nReader Details\n{diagnostics}"));
            }
            feedback(ui, "", false);
            ui.set_dry_run_summary(summary.into());
            ui.set_dry_run_state(
                if outcome == Match::Yes && (!ready || movement_result != Match::Yes) {
                    0
                } else {
                    dry_run_match(outcome).1
                },
            );
            ui.set_dry_run_action(action.into());
            ui.set_dry_run_groups(model(groups));
            ui.set_dry_run_diagnostics(diagnostics.into());
            ui.set_dry_run_report(report.into());
            ui.set_dry_run_open(true);
            if readiness == Some(SkillReadiness::NotFound) {
                ui.set_rule_error_field("skill".into());
                ui.set_rule_error_message("Cast Skill · Skill missing on this character".into());
                ui.invoke_reveal_rule_error();
            }
        }
        Err(error) if request == InspectionRequest::DryRun => {
            feedback(ui, "", false);
            dry_run_message(ui, &format!("Live readings unavailable · {error}"));
        }
        Err(_) => {}
    }
}

fn entity_buff_report(game: Game, entries: &[OwnedBuffInspection]) -> Option<String> {
    if entries.is_empty() {
        return None;
    }
    let mut lines = vec!["Owned Entity Buff Counters".into()];
    lines.extend(entries.iter().map(|entry| {
        let skill = if entry.skill.is_empty() {
            "Any Owned Entity".into()
        } else {
            skill_label(game, &entry.skill).0
        };
        let reading = entry.entities.map_or_else(
            || "Unavailable".into(),
            |(buffed, total)| format!("{buffed}/{total} entities affected"),
        );
        format!("{skill} · {} · {reading}", entry.effect)
    }));
    Some(lines.join("\n"))
}

fn dry_run_match(result: Match) -> (&'static str, i32) {
    match result {
        Match::Yes => ("Pass", 1),
        Match::No => ("Fail", 2),
        Match::Unavailable => ("Unavailable", 0),
    }
}

fn dry_run_message(ui: &AppWindow, message: &str) {
    ui.set_dry_run_summary(message.into());
    ui.set_dry_run_state(0);
    ui.set_dry_run_action("".into());
    ui.set_dry_run_groups(ModelRc::default());
    ui.set_dry_run_diagnostics("".into());
    ui.set_dry_run_report(format!("Dry Run\n{message}").into());
    ui.set_dry_run_open(true);
}

#[cfg(test)]
mod tests;
