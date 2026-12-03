//! Profile-owned Rules drafts and on-demand read-only inspector.
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};

use poe2_auto_flask::game::Game;
use poe2_auto_flask::poe1::skills::SkillReadiness;
use poe2_auto_flask::rule_runtime::{
    check_flask_keys, InspectionRequest, OwnedBuffInspection, RuleInspection, KNOWN_WARCRIES,
};
use poe2_auto_flask::rules::{
    stack_buff_id, Branch, Condition, Evaluator, Field, Group, Match, MatchMode, MovementMode,
    Rule, RuleField, RuleFieldError, RuleSettings, FORTIFICATION_BUFF, MAX_CONDITIONS,
    MAX_FLASK_SLOT, MAX_GROUPS, MAX_RULES,
};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::skill_names::display as skill_label;
use crate::{
    AppWindow, CatalogEntry, DryRunGroup, DryRunRow, Editor, GameColors, RuleCatalog,
    RuleCondition, RuleGroup, RulePanel, RuleRow,
};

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
const KINDS: [Kind; 10] = [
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
        ],
        modes: &["Presence", "Readiness", "Uses Remaining"],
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
];

fn presentation_field(field: Field) -> Field {
    if field == Field::OwnedBoneOffering {
        Field::OwnedEntityBuff
    } else {
        field
    }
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
            condition: Some(0),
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
    revision: Arc<AtomicU64>,
    pending: Arc<AtomicBool>,
    hidden: Arc<AtomicBool>,
    history: Arc<Mutex<[CatalogHistory; 2]>>,
}

type CatalogHistory = BTreeMap<InspectionRequest, BTreeMap<String, String>>;

fn history_key(request: InspectionRequest) -> InspectionRequest {
    match request {
        InspectionRequest::BuffSkills => InspectionRequest::Skills,
        _ => request,
    }
}

impl Preview {
    pub(super) fn invalidate(&self) {
        self.revision.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn set_visible(&self, visible: bool) {
        self.hidden.store(!visible, Ordering::Release);
        if !visible {
            self.invalidate();
        }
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

fn flask_slots(game: Game) -> ModelRc<SharedString> {
    let slots = if game == Game::Poe1 {
        MAX_FLASK_SLOT
    } else {
        2
    };
    strings((1..=slots).map(|number| format!("Flask {number}")))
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
        Field::SkillReady => ("Ready", "Not Ready"),
        Field::AreaName | Field::AreaType => ("Is", "Is Not"),
        _ => ("Present", "Absent"),
    }
}

fn suffix(field: Field) -> &'static str {
    match field {
        Field::LifePercent | Field::ManaPercent | Field::ShieldPercent => "%",
        Field::BuffSeconds => "s",
        _ => "",
    }
}

fn condition_label(ui: &AppWindow, game: Game, condition: &Condition) -> String {
    let (kind, mode) = kind_for(condition.field);
    let kind = &KINDS[kind];
    let operator = evaluator_index(condition);
    let id = condition_id(condition);
    let id = if condition.field.is_skill() {
        skill_label(game, id).0
    } else {
        id.into()
    };
    let qualifier = if id.is_empty() {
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
    let label = if condition.field.is_buff() || condition.field == Field::SkillUsesRemaining {
        kind.modes[mode]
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
    } else {
        String::new()
    };
    format!(
        "{label}{qualifier} {} {}{}{rarity}{range}",
        OPERATORS[operator],
        condition.value,
        suffix(condition.field)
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
    ui.set_rule_profile_enabled(rules.enabled);
    ui.set_rule_rows(model(rules.rules.iter().map(|rule| {
        RuleRow {
            name: if rule.name.trim().is_empty() {
                "Unnamed Rule"
            } else {
                &rule.name
            }
            .into(),
            enabled: rule.enabled,
        }
    })));
    let current_rule = selection.rule.and_then(|index| rules.rules.get(index));
    ui.set_rule_name(current_rule.map_or("", |rule| rule.name.as_str()).into());
    ui.set_rule_enabled(current_rule.is_some_and(|rule| rule.enabled));
    let mut panel = RulePanel {
        rule_index: view_index(selection.rule),
        focus_name: selection.focus_name,
        group_index: selection.group as i32,
        condition_index: view_index(selection.condition),
        kinds: strings(KINDS.iter().map(|kind| {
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
                gem: if condition.field.is_skill() && condition.field != Field::ExertedAttacks {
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
            panel.kind = kind as i32;
            panel.mode = mode as i32;
            let modes = KINDS[kind].modes;
            // Keep the legacy instance-count option editable for existing rules.
            let modes = if field.is_buff() && field != Field::BuffCopies {
                &modes[..3]
            } else {
                modes
            };
            panel.modes = strings(modes.iter().enumerate().map(|(index, label)| {
                if KINDS[kind].fields[index].supports(editor.game) {
                    label.to_string()
                } else {
                    format!("{label} · Unavailable")
                }
            }));
            panel.wide_mode = field.is_skill() || (editor.game == Game::Poe2 && field.is_buff());
            panel.boolean_field = field.is_boolean();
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
            panel.buff_stacks = field == Field::BuffStacks;
            panel.is_exerted = field == Field::ExertedAttacks;
            panel.uses_remaining = field == Field::SkillUsesRemaining;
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
            panel.suffix = suffix(field).into();
            ui.set_rule_value(number(condition.value));
            ui.set_rule_target_id(id.into());
            ui.set_rule_radius(if condition.radius == 0 {
                "".into()
            } else {
                condition.radius.to_string().into()
            });
        }
    }
    ui.set_rule_panel(panel);
    ui.set_rule_capability(if editor.game == Game::Poe2 {
        "PoE2 supports editing and dry runs for available conditions. Custom casting needs a verified game reader.".into()
    } else { "".into() });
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
        RuleField::Name => "name",
        RuleField::Skill => "skill",
        RuleField::Flask => "flask",
        RuleField::Key => "key",
        RuleField::Interval => "interval",
        RuleField::MovementDuration => "movement-duration",
        RuleField::Target => "target",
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
        draft.validate_automation_key(editor.store.settings().automation_key)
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
        Field::LifePercent | Field::ManaPercent | Field::ShieldPercent => 80,
        Field::Life | Field::Mana | Field::Shield => 100,
        _ => 1,
    };
    let evaluator = if field.is_boolean() {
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
        field,
        evaluator,
        value,
        id,
        entity_skill,
        ..Default::default()
    };
}

fn next_id(draft: &RuleSettings) -> u32 {
    (1..)
        .find(|id| draft.rules.iter().all(|rule| rule.id != *id))
        .expect("bounded rule list")
}

pub(super) fn bind(ui: &AppWindow, editor: &Rc<RefCell<Editor>>) {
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
        let draft = &mut editor.edit.config.custom_rules;
        let mut redraw = false;
        let mut key_owner = None;
        match attribute.as_str() {
            "master" => draft.enabled = !draft.enabled,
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
            "id" | "value" | "radius" | "entity-skill" | "source-skill" => {
                let Some(condition) = cursor.condition_mut(draft) else {
                    return;
                };
                match attribute.as_str() {
                    "id" => {
                        condition.id = value.trim().to_owned();
                        condition.field = presentation_field(condition.field);
                        redraw = id_kind(condition.field) != 4;
                    }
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
                    _ => condition.radius = value.parse().unwrap_or(0),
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
        let draft = &mut editor.edit.config.custom_rules;
        if index >= draft.rules.len() {
            return;
        }
        let mut key_owner = None;
        match action.as_str() {
            "open" | "rename" => cursor = Selection::open(index, action == "rename"),
            "toggle" => {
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
                copy.id = next_id(draft);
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
            "action-type" if index < 2 => {
                if let Some(branch) = cursor.branch_mut(draft) {
                    if index == 0 {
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
                        if let Some(kind) = KINDS.get(index) {
                            if kind_for(condition.field).0 != index {
                                update_field(condition, kind.fields[0], false);
                                ui.set_rule_error_field("".into());
                            }
                        }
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
            "buffs" => Some(InspectionRequest::Buffs),
            "stackable-buffs" => Some(InspectionRequest::StackableBuffs),
            "entity-buffs" => Some(InspectionRequest::EntityBuffs),
            "entity-skills" => Some(InspectionRequest::EntitySkills),
            "buff-skills" => Some(InspectionRequest::BuffSkills),
            "skills" => Some(InspectionRequest::Skills),
            "stored-use-skills" => Some(InspectionRequest::StoredUseSkills),
            "warcries" => Some(InspectionRequest::Warcries),
            _ => None,
        };
        if let Some(request) = request {
            inspect(&ui, &mut state.borrow_mut(), request);
            return;
        }
        let mut editor = state.borrow_mut();
        let mut cursor = editor.rule_selection;
        let draft = &mut editor.edit.config.custom_rules;
        match command.as_str() {
            "back" => cursor = Selection::default(),
            "new-rule" if draft.rules.len() < MAX_RULES => {
                let index = draft.rules.len();
                let mut rule = Rule::new(next_id(draft));
                rule.name.clear();
                draft.rules.push(rule);
                cursor = Selection::open(index, true);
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
) -> ModelRc<CatalogEntry> {
    let skills = matches!(
        request,
        InspectionRequest::Skills
            | InspectionRequest::EntitySkills
            | InspectionRequest::BuffSkills
            | InspectionRequest::Warcries
            | InspectionRequest::StoredUseSkills
    );
    let known = match request {
        InspectionRequest::Skills if game == Game::Poe1 => KNOWN_SKILLS,
        InspectionRequest::Buffs if game == Game::Poe1 => KNOWN_BUFFS,
        InspectionRequest::StackableBuffs if game == Game::Poe1 => STACKABLE_BUFFS,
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
        }
    };
    let mut live: Vec<_> = observed.iter().map(|id| entry(id, true, false)).collect();
    live.sort_unstable_by(|a, b| a.label.cmp(&b.label).then_with(|| a.id.cmp(&b.id)));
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
) {
    let entries = picker_entries(game, request, observed, seen);
    match request {
        InspectionRequest::Skills => ui.set_rule_skills(entries),
        InspectionRequest::Buffs => ui.set_rule_buffs(entries),
        InspectionRequest::StackableBuffs => ui.set_rule_stackable_buffs(entries),
        InspectionRequest::EntityBuffs => ui.set_rule_entity_buffs(entries),
        InspectionRequest::EntitySkills => ui.set_rule_entity_skills(entries),
        InspectionRequest::BuffSkills => ui.set_rule_buff_skills(entries),
        InspectionRequest::Warcries => ui.set_rule_warcries(entries),
        InspectionRequest::StoredUseSkills => ui.set_rule_stored_use_skills(entries),
        InspectionRequest::DryRun | InspectionRequest::Flasks => {}
    }
}

fn inspect(ui: &AppWindow, state: &mut Editor, request: InspectionRequest) {
    let Some(branch) = state
        .rule_selection
        .branch(&state.edit.config.custom_rules)
        .cloned()
    else {
        return;
    };
    let game = state.game;
    let preview = state.rule_preview.clone();
    let status = state
        .backend_status
        .as_ref()
        .filter(|s| s.game == Some(game))
        .map(|s| (s.process_id, s.seen_buffs.clone()));
    if request == InspectionRequest::DryRun {
        if let Err(error) = state.snapshot(ui).and_then(|draft| {
            draft.validate_automation_key(state.store.settings().automation_key)?;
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
        if request != InspectionRequest::Flasks {
            set_catalog(ui, game, request, None, &preview.remembered(game, request));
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
    if preview.pending.swap(true, Ordering::AcqRel) {
        if request == InspectionRequest::DryRun {
            feedback(ui, "A live read is already in progress.", false);
        }
        return;
    }
    preview.invalidate();
    let revision = preview.revision.load(Ordering::Relaxed);
    if request == InspectionRequest::DryRun {
        feedback(ui, "Reading game state…", false);
    }
    let weak = ui.as_weak();
    let worker = std::thread::Builder::new()
        .name("rule-preview".into())
        .spawn(move || {
            let value = poe2_auto_flask::telemetry::Reader::open(game, pid)
                .and_then(|mut reader| reader.inspect_rule(&branch, request));
            if let Ok(RuleInspection::Buffs(Some(names)) | RuleInspection::Skills(Some(names))) =
                &value
            {
                preview.remember(game, request, names.iter().map(String::as_str));
            }
            preview.pending.store(false, Ordering::Release);
            if !preview.stale(revision) {
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    if !preview.stale(revision)
                        && ui.get_page() == 4
                        && ui.get_presentation_active()
                    {
                        show_result(
                            &ui,
                            game,
                            request,
                            branch,
                            value,
                            &preview.remembered(game, request),
                        );
                    }
                });
            }
        });
    if let Err(error) = worker {
        state.rule_preview.pending.store(false, Ordering::Release);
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
        Ok(RuleInspection::Buffs(observed) | RuleInspection::Skills(observed)) => {
            set_catalog(ui, game, request, observed.as_deref(), seen);
        }
        Ok(RuleInspection::Flasks(labels)) => {
            ui.set_rule_flask_slots(labels.map_or_else(|| flask_slots(game), strings));
        }
        Ok(RuleInspection::DryRun {
            conditions,
            outcome,
            readiness,
            movement,
            flask,
            deployments,
            counters,
            entity_buffs,
        }) => {
            let (mut action, ready) = if let Some(flask) = flask {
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
                (
                    format!("Cast {label} · {status}\nKeybind  {}", branch.action.key),
                    readiness == Some(SkillReadiness::Usable),
                )
            };
            let movement_result = movement.as_ref().map_or(Match::Yes, |check| check.outcome);
            if let Some(check) = movement {
                let gate = branch.action.movement;
                let requirement = match gate.mode {
                    MovementMode::NotMoving => "Not Running".into(),
                    MovementMode::Moving if gate.min_run_ms == 0 => "Running".into(),
                    MovementMode::Moving => format!("Running for {} ms", gate.min_run_ms),
                };
                let observation = match check.running {
                    Some(true) if gate.min_run_ms > 0 && gate.mode == MovementMode::Moving => {
                        "running, duration tracked during automation"
                    }
                    Some(true) => "running",
                    Some(false) => "not running",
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
                            DryRunRow {
                                label: format!(
                                    "{}  {}",
                                    index + 1,
                                    condition_label(ui, game, condition)
                                )
                                .into(),
                                observed: value.map_or_else(SharedString::default, |value| {
                                    let reading = if condition.field.is_boolean() {
                                        let (positive, negative) = boolean_labels(condition.field);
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
                                }),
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
mod tests {
    use super::*;

    #[test]
    fn flask_rule_round_trips_and_dry_run_identifies_each_failed_condition() {
        use i_slint_backend_testing::{AccessibleRole, ElementHandle};
        use poe2_auto_flask::rule_runtime::FlaskInspection;
        use slint::platform::PointerEventButton;
        use std::time::Duration;

        let _slint = crate::tests::init_slint_test();
        let path =
            std::env::temp_dir().join(format!("auto-flask-rule-action-{}", std::process::id()));
        let missing = path.join("missing.toml");
        let _ = std::fs::remove_dir_all(&path);
        let mut state = Editor::open(path.clone(), &missing).unwrap();
        let ui = AppWindow::new().unwrap();
        ui.window().set_size(slint::PhysicalSize::new(780, 720));
        state.update_ui(&ui);
        let editor = Rc::new(RefCell::new(state));
        crate::bind_profile_editor(&ui, &editor);
        ui.set_page(4);
        ui.show().unwrap();
        ui.invoke_rule_command("new-rule".into());
        ui.invoke_rule_edit("name".into(), "Bleed removal".into());

        let click = |label: &str| {
            ElementHandle::find_by_accessible_label(&ui, label)
                .find(|element| element.accessible_role() == Some(AccessibleRole::Button))
                .unwrap_or_else(|| panic!("Missing {label}"))
                .mock_single_click(PointerEventButton::Left);
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
        };
        i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
        click("Action Type");
        click("Use Flask");
        click("Flask Slot");
        click("Flask 3");
        assert_eq!(ui.get_rule_panel().flask_slot, 3);
        assert_eq!(ui.get_rule_panel().movement_mode, 0);
        click("Movement Mode");
        click("Running");
        assert_eq!(ui.get_rule_panel().movement_mode, 1);
        assert_eq!(ui.get_rule_run_duration(), "0");
        ui.invoke_rule_edit("movement-duration".into(), "750".into());
        click("Movement Mode");
        click("Not Running");
        assert_eq!(ui.get_rule_panel().movement_mode, 2);
        assert!(
            ElementHandle::find_by_accessible_label(&ui, "Minimum Run Time")
                .next()
                .is_none()
        );
        click("Movement Mode");
        click("Any");
        assert_eq!(ui.get_rule_panel().movement_mode, 0);
        assert!(
            !editor.borrow().edit.config.custom_rules.rules[0].branches[0]
                .action
                .movement
                .enabled
        );
        click("Movement Mode");
        click("Running");
        assert_eq!(ui.get_rule_run_duration(), "750");
        assert!(ElementHandle::find_by_accessible_label(&ui, "Rule Keybind")
            .next()
            .is_none());
        ui.invoke_rule_command("buffs".into());
        assert!(ui
            .get_rule_buffs()
            .iter()
            .any(|entry| entry.id == "bleeding" && !entry.observed));
        ui.invoke_save_settings();
        assert!(!ui.get_dirty_settings(), "{}", ui.get_displayed_error());
        let saved = Editor::open(path.clone(), &missing).unwrap();
        let mut branch = saved.edit.config.custom_rules.rules[0].branches[0].clone();
        assert_eq!(branch.action.flask_slot, Some(3));
        assert_eq!(branch.action.binding().unwrap(), None);
        assert!(branch.action.movement.enabled);
        assert_eq!(branch.action.movement.mode, MovementMode::Moving);
        assert_eq!(branch.action.movement.min_run_ms, 750);
        branch.groups[0].conditions.push(Condition {
            field: Field::OwnedEntityBuff,
            id: "offering_defensive".into(),
            entity_skill: "RaiseSpectre".into(),
            value: 1,
            evaluator: Evaluator::Equal,
            ..Condition::default()
        });

        show_result(
            &ui,
            Game::Poe1,
            InspectionRequest::DryRun,
            branch,
            Ok(RuleInspection::DryRun {
                conditions: vec![vec![Some(20.0), Some(1.0)]],
                outcome: Match::No,
                readiness: None,
                movement: None,
                flask: Some(FlaskInspection {
                    label: "Flask 3 · Granite".into(),
                    status: "Not enough charges",
                    ready: false,
                    binding: None,
                    charges: Some(12),
                    cost: Some(30),
                }),
                deployments: None,
                counters: None,
                entity_buffs: vec![OwnedBuffInspection {
                    skill: "RaiseSpectre".into(),
                    effect: "offering_defensive".into(),
                    entities: Some((2, 3)),
                }],
            }),
            &[],
        );
        i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
        assert!(ui.get_dry_run_open());
        let group = ui.get_dry_run_groups().row_data(0).unwrap();
        let row = group.rows.row_data(0).unwrap();
        assert_eq!(row.result, "Fail");
        assert_eq!(row.observed, "Observed  20%");
        assert!(ui.get_dry_run_report().contains("Not enough charges"));
        let details = "Owned Entity Buff Counters\nRaise Spectre · offering_defensive · 2/3 entities affected";
        assert_eq!(ui.get_dry_run_diagnostics(), details);
        assert!(ui.get_dry_run_report().contains(details));
        click("Copy Report");
        click("Close");
        assert!(!ui.get_dry_run_open());
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn picker_history_keeps_expired_buffs_and_skills_scoped_to_their_game() {
        let preview = Preview::default();
        preview.remember(
            Game::Poe1,
            InspectionRequest::StackableBuffs,
            ["fortification"],
        );
        preview.remember(Game::Poe1, InspectionRequest::Warcries, ["RallyingCry"]);
        preview.remember(
            Game::Poe1,
            InspectionRequest::Skills,
            ["rallyingcry", "Convocation"],
        );
        assert_eq!(
            preview.remembered(Game::Poe1, InspectionRequest::Skills),
            ["Convocation", "RallyingCry"]
        );
        assert_eq!(
            preview.remembered(Game::Poe1, InspectionRequest::Warcries),
            ["RallyingCry"]
        );
        assert!(preview
            .remembered(Game::Poe2, InspectionRequest::Buffs)
            .is_empty());
        let buffs = preview.remembered(Game::Poe1, InspectionRequest::Buffs);
        let entries = picker_entries(
            Game::Poe1,
            InspectionRequest::StackableBuffs,
            Some(&[]),
            &buffs,
        );
        let fortification = entries
            .iter()
            .filter(|entry| entry.id == "fortification")
            .collect::<Vec<_>>();
        assert_eq!(fortification.len(), 1);
        assert!(fortification[0].seen && !fortification[0].observed);
    }
}
