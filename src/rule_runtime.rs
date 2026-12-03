//! Shared read-only rule observations and dispatch scheduling.
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::time::{Duration, Instant};

use crate::action::ActionKind;
use crate::action::{dispatch, ActionRequest, Dispatch, DispatchError};
use crate::area::AreaInfo;
use crate::game::Game;
use crate::game_state::LiveVitals;
use crate::input::{AutomationKey, KeyBinding};
use crate::poe1::{
    activation::ActivationGuard,
    buffs::{fortification_count, stack_stat_id, Effect, EffectsSnapshot, EXERTED_ATTACKS_BUFF},
    flasks::{FlaskSnapshot, FLASK_SLOT_COUNT},
    movement::{RunTracker, RUN_ANIMATION_ID, SAMPLE_MAX_GAP},
    nearby::NearbySnapshot,
    offering::{Deployment, OwnedBuffRead, OwnedEntities},
    skills::{DeploymentSkill, NamedSkills, SkillReadiness},
    types::FlaskType,
};
use crate::process::Process;
use crate::rules::{
    stack_buff_id, Branch, Condition, Field, Match, MovementGate, MovementMode, RuleSettings,
    FORTIFICATION_BUFF,
};
use crate::session::GameSession;

#[derive(Default)]
pub(crate) struct RuleRuntime {
    settings: RuleSettings,
    keys: Vec<Vec<Option<KeyBinding>>>,
    last_dispatch: BTreeMap<u32, Instant>,
    needs_movement: bool,
    run_tracker: RunTracker,
    movement: Option<MovementSample>,
}

impl RuleRuntime {
    pub(crate) fn load(
        &mut self,
        settings: &RuleSettings,
        profile_switched: bool,
    ) -> io::Result<()> {
        if profile_switched {
            self.last_dispatch.clear();
            self.reset_movement();
        }
        if self.settings == *settings {
            return Ok(());
        }
        let keys = settings
            .rules
            .iter()
            .map(|rule| {
                rule.branches
                    .iter()
                    .map(|branch| branch.action.binding())
                    .collect()
            })
            .collect::<io::Result<_>>()?;
        self.last_dispatch
            .retain(|id, _| settings.rules.iter().any(|rule| rule.id == *id));
        self.settings = settings.clone();
        self.keys = keys;
        self.needs_movement = settings.enabled
            && settings
                .rules
                .iter()
                .filter(|rule| rule.enabled)
                .any(|rule| {
                    rule.branches
                        .iter()
                        .any(|branch| branch.action.movement.enabled)
                });
        self.reset_movement();
        Ok(())
    }

    pub(crate) fn needs_movement(&self) -> bool {
        self.needs_movement
    }

    pub(crate) fn sample_movement(&mut self, animation: Option<i32>, now: Instant) {
        let running_for = self.run_tracker.running_for(animation, now);
        self.movement = animation.map(|id| MovementSample {
            running: id == RUN_ANIMATION_ID,
            running_for,
        });
    }

    pub(crate) fn reset_movement(&mut self) {
        self.run_tracker.reset();
        self.movement = None;
    }

    pub(crate) fn active(&self) -> bool {
        self.settings.enabled && self.settings.rules.iter().any(|rule| rule.enabled)
    }

    pub(crate) fn conflicts_with(&self, toggle: AutomationKey) -> bool {
        self.active()
            && self
                .settings
                .rules
                .iter()
                .zip(&self.keys)
                .any(|(rule, keys)| {
                    rule.enabled && keys.iter().flatten().any(|key| toggle.conflicts_with(*key))
                })
    }

    pub(crate) fn tick(
        &mut self,
        context: RuleTick<'_>,
        mut skill_allowed: impl FnMut(&str) -> bool,
    ) -> Result<Option<RuleDispatch>, DispatchError> {
        if !self.active() || !custom_input_available(context.game) {
            return Ok(None);
        }
        let RuleTick {
            game,
            process,
            session,
            vitals,
            area,
            reserved,
            flask_keys,
            flask_guard,
            now,
        } = context;
        let mut observation = Observation::new(game, process, session, vitals, area);
        let candidate = self
            .settings
            .rules
            .iter()
            .zip(&self.keys)
            .filter(|(rule, _)| rule.enabled)
            .find_map(|(rule, keys)| {
                rule.branches.iter().zip(keys).find_map(|(branch, &key)| {
                    let elapsed = self
                        .last_dispatch
                        .get(&rule.id)
                        .map_or(Duration::MAX, |last| now.saturating_duration_since(*last));
                    if elapsed < Duration::from_millis(u64::from(branch.action.interval_ms))
                        || key.is_some_and(|key| {
                            reserved.contains(&key) || !skill_allowed(&branch.action.skill)
                        })
                        || movement_matches(branch.action.movement, self.movement) != Match::Yes
                        || branch.evaluate(|condition| observation.read(condition)) != Match::Yes
                    {
                        return None;
                    }
                    let action = if let Some(slot) = branch.action.flask_slot {
                        let slot = usize::from(slot.checked_sub(1)?);
                        let key = *flask_keys.get(slot)?;
                        if flask_guard.slot_recently_sent(slot, now) {
                            return None;
                        }
                        let active = observation.effects()?.slots_active[slot];
                        let flasks = observation.session.poe1_flasks(process).ok()?;
                        if flask_blocker(flasks, slot, active).is_some() {
                            return None;
                        }
                        ActionRequest::flask(slot, key)
                    } else {
                        let key = key?;
                        if observation.readiness(&branch.action.skill)
                            != Some(SkillReadiness::Usable)
                        {
                            return None;
                        }
                        ActionRequest::skill(key)
                    };
                    Some((rule.id, &rule.name, branch, action))
                })
            });
        let Some((id, name, branch, action)) = candidate else {
            return Ok(None);
        };
        let result =
            dispatch(process, action, || {
                let vitals = session.poe1_verify_vitals(process)?;
                if vitals.health.current <= 0 || session.poe1_chat_active(process)? {
                    return Ok(None);
                }
                let effects = session.poe1_verify_effects(process)?;
                if crate::poe1::decision::blocks_grace_period(&effects) {
                    return Ok(None);
                }
                let active = match action.kind {
                    ActionKind::Flask { slot } => effects.slots_active[slot],
                    ActionKind::Skill => false,
                };
                let mut fresh = Observation::new(game, process, session, vitals, area);
                fresh.effects = Some(Some(effects));
                if branch.evaluate(|condition| fresh.read(condition)) != Match::Yes
                    || (action.kind == ActionKind::Skill
                        && fresh.readiness(&branch.action.skill) != Some(SkillReadiness::Usable))
                {
                    return Ok(None);
                }
                let flasks = if let ActionKind::Flask { slot } = action.kind {
                    let flasks = fresh.session.poe1_verify_flasks(process)?;
                    if flask_blocker(&flasks, slot, active).is_some() {
                        return Ok(None);
                    }
                    Some(flasks)
                } else {
                    None
                };
                // An optional reader may span a transition or keyboard action.
                let final_vitals = fresh.session.poe1_verify_vitals(process)?;
                if final_vitals.health.current <= 0 || fresh.session.poe1_chat_active(process)? {
                    return Ok(None);
                }
                fresh.vitals = final_vitals;
                if branch.evaluate(|condition| fresh.read(condition)) != Match::Yes {
                    return Ok(None);
                }
                if branch.action.movement.enabled {
                    let running_for = self
                        .movement
                        .filter(|_| now.elapsed() <= SAMPLE_MAX_GAP)
                        .and_then(|sample| sample.running_for);
                    let movement = fresh.session.poe1_verify_animation(process).ok().map(|id| {
                        MovementSample {
                            running: id == RUN_ANIMATION_ID,
                            running_for,
                        }
                    });
                    if movement_matches(branch.action.movement, movement) != Match::Yes {
                        self.run_tracker.reset();
                        self.movement = None;
                        return Ok(None);
                    }
                }
                Ok(Some((final_vitals, flasks)))
            });
        if matches!(result, Err(DispatchError::Input(_))) {
            // Input failures may represent partial delivery. Delay the retry.
            self.last_dispatch.insert(id, Instant::now());
        }
        match result? {
            Dispatch::Skipped => Ok(None),
            Dispatch::Sent {
                sent_at,
                validated: (vitals, flasks),
            } => {
                self.last_dispatch.insert(id, sent_at);
                println!("Rule {name} -> {}", action.binding.label());
                if let (ActionKind::Flask { slot }, Some(flasks)) = (action.kind, flasks) {
                    let flask = flasks.slots[slot].as_ref().expect("validated flask");
                    flask_guard.mark(slot, flask.flask_type, sent_at, vitals, &flasks);
                    if flask.unique.is_some() {
                        flask_guard.mark_unique(slot, &flasks);
                    }
                    Ok(Some(RuleDispatch::Flask {
                        slot,
                        kind: flask.flask_type,
                    }))
                } else {
                    Ok(Some(RuleDispatch::Skill {
                        name: branch.action.skill.clone(),
                        sent_at,
                    }))
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct MovementSample {
    running: bool,
    running_for: Option<Duration>,
}

fn movement_matches(gate: MovementGate, sample: Option<MovementSample>) -> Match {
    if !gate.enabled {
        return Match::Yes;
    }
    let Some(sample) = sample else {
        return Match::Unavailable;
    };
    match gate.mode {
        MovementMode::NotMoving if !sample.running => Match::Yes,
        MovementMode::Moving if sample.running => {
            if gate.min_run_ms == 0 {
                return Match::Yes;
            }
            match sample.running_for {
                Some(elapsed) if elapsed >= Duration::from_millis(u64::from(gate.min_run_ms)) => {
                    Match::Yes
                }
                Some(_) => Match::No,
                None => Match::Unavailable,
            }
        }
        _ => Match::No,
    }
}

pub const fn custom_input_available(game: Game) -> bool {
    matches!(game, Game::Poe1)
}

pub(crate) struct RuleTick<'a> {
    pub game: Game,
    pub process: &'a Process,
    pub session: &'a mut GameSession,
    pub vitals: LiveVitals,
    pub area: &'a AreaInfo,
    pub reserved: &'a [KeyBinding],
    pub flask_keys: &'a [KeyBinding; FLASK_SLOT_COUNT],
    pub flask_guard: &'a mut ActivationGuard,
    pub now: Instant,
}

pub(crate) enum RuleDispatch {
    Skill { name: String, sent_at: Instant },
    Flask { slot: usize, kind: FlaskType },
}

fn flask_blocker(flasks: &FlaskSnapshot, slot: usize, active: bool) -> Option<&'static str> {
    let Some(flask) = flasks.slots[slot].as_ref() else {
        return Some("No usable flask in this slot");
    };
    match flask.remaining_uses() {
        None => Some("Charge cost unavailable"),
        Some(0) => Some("Not enough charges"),
        Some(_) if active => Some("Flask effect already active"),
        Some(_) => None,
    }
}

pub(crate) struct Observation<'a> {
    game: Game,
    process: &'a Process,
    session: &'a mut GameSession,
    vitals: LiveVitals,
    area: &'a AreaInfo,
    effects: Option<Option<EffectsSnapshot>>,
    stack_stats: Option<Option<BTreeMap<u32, i32>>>,
    poe2_effects: Option<Option<Vec<crate::poe2::buffs::DebugStatusEffect>>>,
    nearby: Option<Option<NearbySnapshot>>,
    owned_count: Option<Option<usize>>,
    entity_buff_read: OwnedBuffRead,
    owned_buffs: Option<Option<OwnedEntities>>,
    deployment_skills: Option<Option<Vec<DeploymentSkill>>>,
    deployments: Option<Option<BTreeMap<Deployment, usize>>>,
    deployment_buffs: BTreeMap<Vec<u16>, Option<OwnedEntities>>,
    skills: Option<Option<NamedSkills>>,
}

impl<'a> Observation<'a> {
    pub(crate) fn new(
        game: Game,
        process: &'a Process,
        session: &'a mut GameSession,
        vitals: LiveVitals,
        area: &'a AreaInfo,
    ) -> Self {
        Self {
            game,
            process,
            session,
            vitals,
            area,
            effects: None,
            stack_stats: None,
            poe2_effects: None,
            nearby: None,
            owned_count: None,
            entity_buff_read: OwnedBuffRead::Names,
            owned_buffs: None,
            deployment_skills: None,
            deployments: None,
            deployment_buffs: BTreeMap::new(),
            skills: None,
        }
    }

    fn effects(&mut self) -> Option<&EffectsSnapshot> {
        self.effects
            .get_or_insert_with(|| self.session.poe1_effects(self.process).ok().cloned())
            .as_ref()
    }

    fn poe2_effects(&mut self) -> Option<&[crate::poe2::buffs::DebugStatusEffect]> {
        self.poe2_effects
            .get_or_insert_with(|| {
                let probe = self.session.poe2_probe().ok()?;
                let buffs = crate::poe2::buffs::resolve_flask_probe(self.process, probe).ok()?;
                let sample = crate::poe2::buffs::sample_flask_effects(self.process, &buffs).ok()?;
                // The diagnostics reader can return partial output. Allow
                // negative and count comparisons only on a complete read.
                if sample.status_effect_count != sample.raw.len()
                    || sample
                        .raw
                        .iter()
                        .any(|effect| effect.definition_name.is_none())
                {
                    return None;
                }
                crate::poe2::sample_vitals(self.process, probe).ok()?;
                Some(sample.raw)
            })
            .as_deref()
    }

    fn owned_buffs(&mut self) -> Option<&OwnedEntities> {
        if self.owned_buffs.is_none() {
            let sample = self
                .session
                .poe1_owned_entities(self.process, self.entity_buff_read, None)
                .ok();
            if let Some(sample) = &sample {
                self.owned_count = Some(Some(sample.count));
            }
            self.owned_buffs = Some(sample);
        }
        self.owned_buffs.as_ref()?.as_ref()
    }

    fn deployment_skills(&mut self) -> Option<&[DeploymentSkill]> {
        self.deployment_skills
            .get_or_insert_with(|| {
                self.session
                    .poe1_deployment_skills(self.process, false)
                    .ok()
            })
            .as_deref()
    }

    fn deployments(&mut self) -> Option<&BTreeMap<Deployment, usize>> {
        self.deployments
            .get_or_insert_with(|| self.session.poe1_deployment_counts(self.process).ok())
            .as_ref()
    }

    fn entity_buffs(&mut self, skill: &str) -> Option<&OwnedEntities> {
        if skill.is_empty() {
            return self.owned_buffs();
        }
        let sources = deployment_sources(self.deployment_skills()?, skill)?;
        self.deployment_buffs
            .entry(sources)
            .or_insert_with_key(|sources| {
                self.session
                    .poe1_owned_entities(self.process, self.entity_buff_read, Some(sources))
                    .ok()
            })
            .as_ref()
    }

    fn buff_names(&mut self) -> Option<Vec<String>> {
        let mut names: Vec<_> = match self.game {
            Game::Poe1 => self
                .effects()?
                .effects
                .iter()
                .map(|effect| effect.name.clone())
                .collect(),
            Game::Poe2 => self
                .poe2_effects()?
                .iter()
                .filter_map(|effect| effect.definition_name.clone())
                .collect(),
        };
        names.sort_unstable();
        names.dedup();
        Some(names)
    }

    pub(crate) fn readiness(&mut self, id: &str) -> Option<SkillReadiness> {
        if self.game != Game::Poe1 {
            return None;
        }
        self.skills().map(|skills| skills.readiness(id))
    }

    fn skills(&mut self) -> Option<&NamedSkills> {
        self.skills
            .get_or_insert_with(|| self.session.poe1_named_skills(self.process).ok())
            .as_ref()
    }

    fn buff_stacks(&mut self, buff: &str, source: &str) -> Option<u16> {
        let buff = stack_buff_id(buff);
        if buff.eq_ignore_ascii_case(FORTIFICATION_BUFF) {
            let has_record = self
                .effects()?
                .effects
                .iter()
                .any(|effect| effect.name == FORTIFICATION_BUFF);
            return fortification_count(self.stack_stats()?, has_record, !source.is_empty());
        }
        let Some(stat_id) = stack_stat_id(buff) else {
            return self.effect_counter(buff, source);
        };
        let stat = self
            .stack_stats()?
            .get(&stat_id)
            .copied()
            .map(u16::try_from)
            .transpose()
            .ok()?;
        if source.is_empty() && stat.is_some() {
            return stat;
        }
        let has_record = self
            .effects()?
            .effects
            .iter()
            .any(|effect| effect.name.eq_ignore_ascii_case(buff));
        let recorded = self.effect_counter(buff, source)?;
        stack_stat_fallback(stat, has_record, recorded)
    }

    fn stack_stats(&mut self) -> Option<&BTreeMap<u32, i32>> {
        self.stack_stats
            .get_or_insert_with(|| self.session.poe1_stack_stats(self.process).ok())
            .as_ref()
    }

    fn effect_counter(&mut self, buff: &str, source: &str) -> Option<u16> {
        if source.is_empty() {
            return effect_stacks(&self.effects()?.effects, buff, None);
        }
        // Cache both reads before borrowing the observations together.
        self.effects()?;
        self.deployment_skills()?;
        let effects = &self.effects.as_ref()?.as_ref()?.effects;
        let skills = self.deployment_skills.as_ref()?.as_deref()?;
        effect_stacks(effects, buff, Some((skills, source)))
    }

    pub(crate) fn read(&mut self, condition: &Condition) -> Option<f64> {
        let field = condition.field;
        if !field.supports(self.game) {
            return None;
        }
        let boolean = |value: bool| Some(f64::from(u8::from(value)));
        match field {
            Field::Life
            | Field::Mana
            | Field::Shield
            | Field::LifePercent
            | Field::ManaPercent
            | Field::ShieldPercent => {
                let pool = match field {
                    Field::Life | Field::LifePercent => Some(self.vitals.health),
                    Field::Mana | Field::ManaPercent => self.vitals.mana,
                    _ => self.vitals.energy_shield,
                };
                if matches!(field, Field::Mana | Field::Shield)
                    && self.game == Game::Poe1
                    && pool.is_none()
                {
                    return Some(0.0);
                }
                let pool = pool?;
                match field {
                    Field::LifePercent | Field::ManaPercent | Field::ShieldPercent => {
                        let maximum = pool.usable_max();
                        (maximum > 0).then(|| 100.0 * f64::from(pool.current) / f64::from(maximum))
                    }
                    _ => Some(f64::from(pool.current)),
                }
            }
            Field::PlayerBuff | Field::BuffCopies | Field::BuffSeconds => match self.game {
                Game::Poe1 => buff_value(
                    condition,
                    self.effects()?
                        .effects
                        .iter()
                        .map(|effect| (effect.name.as_str(), Some(effect.time_left))),
                ),
                Game::Poe2 => buff_value(
                    condition,
                    self.poe2_effects()?.iter().filter_map(|effect| {
                        Some((effect.definition_name.as_deref()?, effect.time_left))
                    }),
                ),
            },
            Field::BuffStacks => self
                .buff_stacks(&condition.id, &condition.source_skill)
                .map(f64::from),
            Field::ExertedAttacks => self
                .buff_stacks(EXERTED_ATTACKS_BUFF, &condition.id)
                .map(f64::from),
            Field::SkillUsesRemaining => {
                self.skills()?.uses_remaining(&condition.id).map(f64::from)
            }
            Field::NearbyEnemies | Field::NearbyCorpses => {
                let snapshot = self
                    .nearby
                    .get_or_insert_with(|| self.session.poe1_nearby(self.process).ok())
                    .as_ref()?;
                let radius = f32::from(condition.radius);
                let count = if field == Field::NearbyEnemies {
                    snapshot
                        .counts_at(radius)
                        .get(usize::from(condition.rarity)..)?
                        .iter()
                        .sum::<usize>()
                } else {
                    snapshot.corpses_at(radius)
                };
                Some(count as f64)
            }
            Field::SkillPresent | Field::SkillReady => {
                let state = self.readiness(&condition.id)?;
                match (field, state) {
                    (Field::SkillPresent, status) => boolean(status != SkillReadiness::NotFound),
                    (_, SkillReadiness::Ambiguous | SkillReadiness::NotFound) => None,
                    (_, status) => boolean(status == SkillReadiness::Usable),
                }
            }
            Field::AreaName => boolean(
                self.area.name.eq_ignore_ascii_case(&condition.id)
                    || self.area.id.eq_ignore_ascii_case(&condition.id),
            ),
            Field::AreaType => boolean(self.area.kind() == condition.id),
            Field::OwnedEntityCount if !condition.entity_skill.is_empty() => {
                let sources =
                    deployment_sources(self.deployment_skills()?, &condition.entity_skill)?;
                let count = count_deployments(self.deployments()?, &sources);
                Some(count as f64)
            }
            Field::OwnedEntityCount => self
                .owned_count
                .get_or_insert_with(|| {
                    self.session
                        .poe1_owned_entities(self.process, OwnedBuffRead::Skip, None)
                        .ok()
                        .map(|state| state.count)
                })
                .map(|count| count as f64),
            Field::OwnedBoneOffering | Field::OwnedEntityBuff => boolean(
                self.entity_buffs(&condition.entity_skill)?
                    .buffs
                    .contains(&owned_entity_buff_id(condition)?.to_ascii_lowercase()),
            ),
        }
    }
}

fn stack_stat_fallback(stat: Option<u16>, has_record: bool, recorded: u16) -> Option<u16> {
    // An aggregate stat cannot establish how many stacks came from a skill.
    if recorded == 0 && stat.map_or(has_record, |count| count > 0) {
        return None;
    }
    Some(recorded)
}

fn buff_source_name(skills: &[DeploymentSkill], packed_id: u32) -> Option<&str> {
    if packed_id == 0 {
        return None;
    }
    let exact = skills.iter().any(|skill| skill.packed_id == packed_id);
    let mut matches = skills.iter().filter(|skill| {
        if exact {
            skill.packed_id == packed_id
        } else if packed_id >> 16 != 0 {
            skill.packed_id >> 16 == packed_id >> 16
        } else {
            skill.source == packed_id as u16
        }
    });
    let name = matches.next()?.name.as_str();
    matches
        .all(|skill| skill.name.eq_ignore_ascii_case(name))
        .then_some(name)
}

fn effect_stacks(
    effects: &[Effect],
    id: &str,
    scope: Option<(&[DeploymentSkill], &str)>,
) -> Option<u16> {
    if let Some((skills, name)) = scope {
        if !skills
            .iter()
            .any(|skill| skill.packed_id != 0 && skill.name.eq_ignore_ascii_case(name))
        {
            return None;
        }
    }
    let mut stacks = 0;
    for effect in effects
        .iter()
        .filter(|effect| effect.name.eq_ignore_ascii_case(id))
    {
        let counter = effect.counter;
        if let Some((skills, name)) = scope {
            if counter.from_other_entity {
                continue;
            }
            if !buff_source_name(skills, counter.source_skill)?.eq_ignore_ascii_case(name) {
                continue;
            }
        }
        // Stack counters are values on records. Duplicate records can carry
        // the same count, so use the highest count in the selected scope.
        let count = counter.stacks?;
        if id.eq_ignore_ascii_case("corrupted_blood") && !(1..=10).contains(&count) {
            return None;
        }
        stacks = stacks.max(count);
    }
    Some(stacks)
}

fn deployment_sources(skills: &[DeploymentSkill], name: &str) -> Option<Vec<u16>> {
    let mut sources: Vec<_> = skills
        .iter()
        .filter(|skill| skill.source != 0 && skill.name.eq_ignore_ascii_case(name))
        .map(|skill| skill.source)
        .collect();
    if sources.is_empty()
        || skills
            .iter()
            .any(|skill| sources.contains(&skill.source) && !skill.name.eq_ignore_ascii_case(name))
    {
        return None;
    }
    sources.sort_unstable();
    sources.dedup();
    Some(sources)
}

fn count_deployments(counts: &BTreeMap<Deployment, usize>, sources: &[u16]) -> usize {
    counts
        .iter()
        .filter(|(deployment, _)| sources.contains(&deployment.source))
        .map(|(_, count)| count)
        .sum()
}

fn buff_value<'a>(
    condition: &Condition,
    effects: impl Iterator<Item = (&'a str, Option<f32>)>,
) -> Option<f64> {
    let effects = effects.filter(|(name, _)| name.eq_ignore_ascii_case(&condition.id));
    match condition.field {
        Field::PlayerBuff => Some(if effects.count() == 0 { 0.0 } else { 1.0 }),
        Field::BuffCopies => Some(effects.count() as f64),
        Field::BuffSeconds => {
            let mut longest = None;
            for (_, remaining) in effects {
                let time = remaining.filter(|time| time.is_finite() && *time >= 0.0)?;
                longest = Some(longest.map_or(time, |prev| f32::max(prev, time)));
            }
            longest.map(f64::from)
        }
        _ => None,
    }
}

/// Check local game mappings when they are available. The game policy checks
/// its current, reloaded bindings again before it can send a key.
pub fn check_flask_keys(game: Game, settings: &RuleSettings) -> io::Result<()> {
    if !settings.enabled || !settings.rules.iter().any(|rule| rule.enabled) {
        return Ok(());
    }
    let keys = match game {
        Game::Poe1 => crate::poe1::bindings::BindingManager::load()
            .ok()
            .and_then(|manager| match manager.current() {
                crate::poe1::bindings::BindingState::Ready(keys) => Some(keys.to_vec()),
                _ => None,
            }),
        Game::Poe2 => crate::poe2::bindings::BindingManager::load()
            .ok()
            .and_then(|manager| match manager.current() {
                crate::poe2::bindings::GameBindings::Keyboard { life, mana, .. } => {
                    Some(vec![*life, *mana])
                }
                _ => None,
            }),
    };
    if let Some(keys) = keys {
        for rule in settings.rules.iter().filter(|rule| rule.enabled) {
            for (index, branch) in rule.branches.iter().enumerate() {
                let Some(key) = branch.action.binding()? else {
                    continue;
                };
                if keys.contains(&key) {
                    return Err(crate::rules::RuleFieldError::at(
                        rule,
                        index,
                        None,
                        crate::rules::RuleField::Key,
                        format!("{} is assigned to a game flask", key.label()),
                    ));
                }
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum InspectionRequest {
    DryRun,
    Flasks,
    Buffs,
    StackableBuffs,
    EntityBuffs,
    EntitySkills,
    BuffSkills,
    Skills,
    StoredUseSkills,
    Warcries,
}

pub const KNOWN_WARCRIES: &[&str] = &[
    "AncestralCry",
    "BattlemagesCry",
    "EnduringCry",
    "GeneralsCry",
    "InfernalCry",
    "IntimidatingCry",
    "RallyingCry",
    "SeismicCry",
    "VengefulCry",
];

#[derive(Debug)]
pub enum RuleInspection {
    DryRun {
        conditions: Vec<Vec<Option<f64>>>,
        outcome: Match,
        readiness: Option<SkillReadiness>,
        movement: Option<MovementInspection>,
        flask: Option<FlaskInspection>,
        deployments: Option<String>,
        counters: Option<String>,
        entity_buffs: Vec<OwnedBuffInspection>,
    },
    Buffs(Option<Vec<String>>),
    Skills(Option<Vec<String>>),
    Flasks(Option<Vec<String>>),
}

#[derive(Debug)]
pub struct MovementInspection {
    pub running: Option<bool>,
    pub outcome: Match,
}

#[derive(Debug)]
pub struct OwnedBuffInspection {
    pub skill: String,
    pub effect: String,
    /// Buffed and total living, awake entities in the selected scope.
    pub entities: Option<(usize, usize)>,
}

#[derive(Debug)]
pub struct FlaskInspection {
    pub label: String,
    pub status: &'static str,
    pub ready: bool,
    pub binding: Option<KeyBinding>,
    pub charges: Option<i32>,
    pub cost: Option<i32>,
}

fn flask_label(flasks: &FlaskSnapshot, slot: usize) -> String {
    flasks.slots[slot].as_ref().map_or_else(
        || format!("Flask {} · Empty or unsupported", slot + 1),
        |flask| {
            let name = flask
                .unique
                .map_or(flask.flask_type.name(), |unique| unique.name());
            format!("Flask {} · {name}", slot + 1)
        },
    )
}

fn inspect_flask(
    game: Game,
    process: &Process,
    sample: &mut Observation<'_>,
    number: u8,
) -> FlaskInspection {
    let mut result = FlaskInspection {
        label: format!("Flask {number}"),
        status: "Flask data unavailable",
        ready: false,
        binding: None,
        charges: None,
        cost: None,
    };
    if game != Game::Poe1 {
        result.status = "Flask actions are currently available in PoE1";
        return result;
    }
    let Some(slot) = number
        .checked_sub(1)
        .map(usize::from)
        .filter(|&slot| slot < FLASK_SLOT_COUNT)
    else {
        return result;
    };
    let active = sample.effects().map(|effects| effects.slots_active[slot]);
    let Ok(flasks) = sample.session.poe1_flasks(process) else {
        return result;
    };
    result.label = flask_label(flasks, slot);
    if let Some(flask) = &flasks.slots[slot] {
        result.charges = Some(flask.current_charges);
        result.cost = flask.effective_per_use;
    }
    use crate::poe1::bindings::{BindingManager, BindingState};
    result.binding = BindingManager::load()
        .ok()
        .and_then(|manager| match manager.current() {
            BindingState::Ready(keys) => Some(keys[slot]),
            BindingState::Unavailable(_) => None,
        });
    let blocker = flask_blocker(flasks, slot, active.unwrap_or_default())
        .or_else(|| active.is_none().then_some("Flask effects unavailable"))
        .or_else(|| {
            result
                .binding
                .is_none()
                .then_some("Game binding unavailable")
        });
    result.status = blocker.unwrap_or("Flask ready");
    result.ready = blocker.is_none();
    result
}

pub(crate) fn inspect(
    game: Game,
    process: &Process,
    session: &mut GameSession,
    branch: &Branch,
    request: InspectionRequest,
) -> io::Result<RuleInspection> {
    session.refresh(process)?;
    let vitals = session.vitals(process)?;
    let area = match game {
        Game::Poe1 => session.poe1_area(process)?.clone(),
        Game::Poe2 => crate::poe2::area::resolve_area_info(process, session.poe2_probe()?)?,
    };
    let mut sample = Observation::new(game, process, session, vitals, &area);
    match request {
        InspectionRequest::Flasks => {
            let labels = sample.session.poe1_flasks(process).ok().map(|flasks| {
                (0..FLASK_SLOT_COUNT)
                    .map(|slot| flask_label(flasks, slot))
                    .collect()
            });
            return Ok(RuleInspection::Flasks(labels));
        }
        InspectionRequest::Buffs => return Ok(RuleInspection::Buffs(sample.buff_names())),
        InspectionRequest::StackableBuffs => {
            return Ok(RuleInspection::Buffs(
                sample
                    .effects()
                    .map(|effects| stackable_buff_names(&effects.effects)),
            ));
        }
        InspectionRequest::EntityBuffs => {
            return Ok(RuleInspection::Buffs(
                sample
                    .owned_buffs()
                    .map(|entries| entries.buffs.iter().cloned().collect()),
            ));
        }
        InspectionRequest::Skills | InspectionRequest::BuffSkills => {
            return Ok(RuleInspection::Skills(
                sample.session.poe1_skill_ids(process).ok(),
            ))
        }
        InspectionRequest::EntitySkills => {
            return Ok(RuleInspection::Skills(deployment_catalog(&mut sample)));
        }
        InspectionRequest::StoredUseSkills => {
            return Ok(RuleInspection::Skills(
                sample.skills().map(NamedSkills::skills_with_stored_uses),
            ));
        }
        InspectionRequest::Warcries => {
            return Ok(RuleInspection::Skills(warcry_catalog(&mut sample)))
        }
        InspectionRequest::DryRun => {}
    }
    sample.entity_buff_read = OwnedBuffRead::Counts;
    let conditions = branch
        .groups
        .iter()
        .map(|group| {
            group
                .conditions
                .iter()
                .map(|condition| sample.read(condition))
                .collect()
        })
        .collect();
    let outcome = branch.evaluate(|condition| sample.read(condition));
    let gate = branch.action.movement;
    let movement = gate.enabled.then(|| {
        let observation = sample
            .session
            .poe1_animation(process)
            .ok()
            .map(|id| MovementSample {
                running: id == RUN_ANIMATION_ID,
                running_for: None,
            });
        MovementInspection {
            running: observation.map(|sample| sample.running),
            outcome: movement_matches(gate, observation),
        }
    });
    let flask = branch
        .action
        .flask_slot
        .map(|slot| inspect_flask(game, process, &mut sample, slot));
    let readiness = if flask.is_none() {
        sample.readiness(&branch.action.skill)
    } else {
        None
    };
    let selected_skills: BTreeSet<_> = branch
        .groups
        .iter()
        .flat_map(|group| &group.conditions)
        .map(|condition| condition.entity_skill.as_str())
        .filter(|skill| !skill.is_empty())
        .collect();
    let deployments = (!selected_skills.is_empty()).then(|| {
        let sources: Vec<_> = selected_skills
            .iter()
            .map(|skill| {
                let sources = sample
                    .deployment_skills()
                    .and_then(|skills| deployment_sources(skills, skill));
                sources.map_or_else(
                    || format!("{skill} · source unavailable"),
                    |sources| {
                        format!(
                            "{skill} · source {}",
                            sources
                                .iter()
                                .map(u16::to_string)
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    },
                )
            })
            .collect();
        let counts = sample.deployments().map_or_else(
            || "unavailable".into(),
            |counts| {
                if counts.is_empty() {
                    return "none".into();
                }
                let mut entries: Vec<_> = counts
                    .iter()
                    .take(8)
                    .map(|(deployment, count)| {
                        format!(
                            "type {} / source {} × {count}",
                            deployment.kind, deployment.source
                        )
                    })
                    .collect();
                if counts.len() > 8 {
                    entries.push(format!("{} more", counts.len() - 8));
                }
                entries.join(" · ")
            },
        );
        format!("{}\nDeployments · {counts}", sources.join(" · "))
    });
    Ok(RuleInspection::DryRun {
        conditions,
        outcome,
        readiness,
        movement,
        flask,
        deployments,
        counters: counter_details(branch, &mut sample),
        entity_buffs: entity_buff_details(branch, &mut sample),
    })
}

fn owned_entity_buff_id(condition: &Condition) -> Option<&str> {
    match condition.field {
        Field::OwnedEntityBuff => Some(&condition.id),
        Field::OwnedBoneOffering => Some("offering_defensive"),
        _ => None,
    }
}

fn entity_buff_details(branch: &Branch, sample: &mut Observation<'_>) -> Vec<OwnedBuffInspection> {
    if sample.game != Game::Poe1 {
        return Vec::new();
    }
    let targets: BTreeSet<_> = branch
        .groups
        .iter()
        .flat_map(|group| &group.conditions)
        .filter_map(|condition| {
            Some((
                condition.entity_skill.as_str(),
                owned_entity_buff_id(condition)?.to_ascii_lowercase(),
            ))
        })
        .collect();
    targets
        .into_iter()
        .map(|(skill, effect)| {
            let entities = sample.entity_buffs(skill).map(|state| {
                (
                    state.buff_counts.get(&effect).copied().unwrap_or(0),
                    state.count,
                )
            });
            OwnedBuffInspection {
                skill: skill.to_owned(),
                effect,
                entities,
            }
        })
        .collect()
}

fn counter_details(branch: &Branch, sample: &mut Observation<'_>) -> Option<String> {
    if sample.game != Game::Poe1 {
        return None;
    }
    let targets: BTreeSet<_> = branch
        .groups
        .iter()
        .flat_map(|group| &group.conditions)
        .filter_map(|condition| match condition.field {
            Field::BuffStacks
                if !stack_buff_id(&condition.id).eq_ignore_ascii_case(FORTIFICATION_BUFF) =>
            {
                Some(stack_buff_id(&condition.id).to_ascii_lowercase())
            }
            Field::ExertedAttacks => Some(EXERTED_ATTACKS_BUFF.to_owned()),
            _ => None,
        })
        .collect();
    if targets.is_empty() {
        return None;
    }
    let mut records: Vec<_> = targets
        .iter()
        .filter_map(|buff| {
            let id = stack_stat_id(buff)?;
            let stat = sample.stack_stats.as_ref()?.as_ref()?.get(&id)?;
            Some(format!("{buff} × {stat} (player stat)"))
        })
        .collect();
    if sample.effects().is_some() {
        let _ = sample.deployment_skills();
        let effects = sample.effects.as_ref()?.as_ref()?;
        let skills = sample
            .deployment_skills
            .as_ref()
            .and_then(Option::as_deref)
            .unwrap_or_default();
        records.extend(
            effects
                .effects
                .iter()
                .filter(|effect| {
                    effect.name != FORTIFICATION_BUFF
                        && targets.contains(&effect.name.to_ascii_lowercase())
                })
                .take(8)
                .map(|effect| {
                    let counter = effect.counter;
                    let source = if counter.from_other_entity {
                        "other entity"
                    } else {
                        buff_source_name(skills, counter.source_skill).unwrap_or("unresolved")
                    };
                    format!(
                        "{} × {} ({source}, source {:08X})",
                        effect.name,
                        counter
                            .stacks
                            .map_or_else(|| "unavailable".into(), |stacks| stacks.to_string()),
                        counter.source_skill,
                    )
                }),
        );
    }
    (!records.is_empty()).then(|| format!("Player Buff Counters\n{}", records.join("\n")))
}

fn stackable_buff_names(effects: &[Effect]) -> Vec<String> {
    effects
        .iter()
        .filter(|effect| effect.has_stack_counter())
        .map(|effect| effect.name.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn warcry_catalog(sample: &mut Observation<'_>) -> Option<Vec<String>> {
    let skills = sample
        .session
        .poe1_deployment_skills(sample.process, true)
        .ok()?;
    let exertion_sources: BTreeSet<_> = sample
        .effects()
        .into_iter()
        .flat_map(|effects| &effects.effects)
        .filter(|effect| effect.name == EXERTED_ATTACKS_BUFF && !effect.counter.from_other_entity)
        .filter_map(|effect| buff_source_name(&skills, effect.counter.source_skill))
        .collect();
    Some(
        skills
            .iter()
            .filter(|skill| {
                skill.tags.as_ref().is_some_and(|tags| tags.warcry)
                    || KNOWN_WARCRIES
                        .iter()
                        .any(|id| skill.name.eq_ignore_ascii_case(id))
                    || exertion_sources.contains(skill.name.as_str())
            })
            .map(|skill| skill.name.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect(),
    )
}

fn deployment_catalog(sample: &mut Observation<'_>) -> Option<Vec<String>> {
    let skills = sample
        .session
        .poe1_deployment_skills(sample.process, true)
        .ok()?;
    let observed: BTreeSet<u16> = sample
        .deployments()
        .into_iter()
        .flatten()
        .map(|(deployment, _)| deployment.source)
        .collect();
    let mut names = BTreeMap::new();
    for skill in skills {
        if skill.tags.as_ref().is_none_or(|tags| tags.creates_entity)
            || observed.contains(&skill.source)
        {
            names
                .entry(skill.name.to_ascii_lowercase())
                .or_insert(skill.name);
        }
    }
    Some(names.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::poe1::buffs::EffectCounter;
    use crate::poe1::flasks::FlaskSlot;
    use crate::poe1::recovery::RecoveryKind;

    #[test]
    fn movement_gate_requires_continuous_running_or_a_confirmed_non_run_animation() {
        let now = Instant::now();
        let mut runtime = RuleRuntime::default();
        let gate = MovementGate {
            enabled: true,
            min_run_ms: 200,
            ..MovementGate::default()
        };
        let stationary = MovementGate {
            mode: MovementMode::NotMoving,
            ..gate
        };
        assert_eq!(movement_matches(MovementGate::default(), None), Match::Yes);
        assert_eq!(movement_matches(stationary, None), Match::Unavailable);
        runtime.sample_movement(Some(RUN_ANIMATION_ID), now);
        assert_eq!(movement_matches(gate, runtime.movement), Match::No);
        assert_eq!(movement_matches(stationary, runtime.movement), Match::No);
        runtime.sample_movement(Some(RUN_ANIMATION_ID), now + Duration::from_millis(200));
        assert_eq!(movement_matches(gate, runtime.movement), Match::Yes);
        runtime.sample_movement(Some(0), now + Duration::from_millis(300));
        assert_eq!(movement_matches(stationary, runtime.movement), Match::Yes);
        runtime.sample_movement(Some(RUN_ANIMATION_ID), now + Duration::from_millis(400));
        assert_eq!(movement_matches(gate, runtime.movement), Match::No);
        runtime.reset_movement();
        assert_eq!(movement_matches(gate, runtime.movement), Match::Unavailable);
    }

    #[test]
    fn flask_actions_require_a_usable_slot_with_confirmed_charges() {
        let mut flasks = FlaskSnapshot {
            slots: Default::default(),
        };
        assert_eq!(
            flask_blocker(&flasks, 0, false),
            Some("No usable flask in this slot")
        );
        flasks.slots[0] = Some(FlaskSlot {
            item_path: "FlaskLife11".into(),
            flask_type: FlaskType::Life,
            unique: None,
            current_charges: 14,
            raw_per_use: 15,
            effective_per_use: None,
            recovery: RecoveryKind::Gradual,
        });
        assert_eq!(
            flask_blocker(&flasks, 0, false),
            Some("Charge cost unavailable")
        );
        flasks.slots[0].as_mut().unwrap().effective_per_use = Some(15);
        assert_eq!(flask_blocker(&flasks, 0, false), Some("Not enough charges"));
        flasks.slots[0].as_mut().unwrap().current_charges = 15;
        assert_eq!(
            flask_blocker(&flasks, 0, true),
            Some("Flask effect already active")
        );
        assert_eq!(flask_blocker(&flasks, 0, false), None);
    }

    #[test]
    fn stat_backed_buff_alias_and_missing_source_counts() {
        assert_eq!(stack_buff_id("fortify"), FORTIFICATION_BUFF);
        assert!(stack_stat_id("endurance_charge").is_some());
        assert_eq!(stack_stat_id("herald_of_agony_stack"), None);
        assert_eq!(stack_stat_fallback(None, false, 0), Some(0));
        assert_eq!(stack_stat_fallback(None, true, 0), None);
        assert_eq!(stack_stat_fallback(Some(20), false, 0), None);
        assert_eq!(stack_stat_fallback(Some(20), true, 19), Some(19));
    }

    #[test]
    fn buff_counters_use_recorded_stacks_and_resolve_each_warcry_independently() {
        let skill = |name: &str, packed_id: u32| DeploymentSkill {
            name: name.into(),
            packed_id,
            source: packed_id as u16,
            tags: None,
        };
        let effect = |name: &str, stacks, source_skill| Effect {
            name: name.into(),
            flask_slot: None,
            buff_type: 0,
            time_left: f32::INFINITY,
            counter: EffectCounter {
                stacks,
                source_skill,
                from_other_entity: false,
                shows_count: false,
            },
        };
        let skills = [
            skill("RallyingCry", 0x97c9_8009),
            skill("IntimidatingCry", 0x3e4b_8402),
        ];
        let virulence = "herald_of_agony_stack";
        let mut effects = vec![
            effect(virulence, Some(26), 0),
            effect(virulence, Some(26), 0),
            effect(EXERTED_ATTACKS_BUFF, Some(5), 0x97c9_8009),
            effect(EXERTED_ATTACKS_BUFF, Some(2), 0x3e4b_8402),
        ];
        effects.push(effect("onslaught", Some(1), 0));
        let mut fortify = effect("fortify", Some(1), 0);
        fortify.counter.shows_count = true;
        effects.push(fortify);
        assert_eq!(effect_stacks(&effects, virulence, None), Some(26));
        assert_eq!(stackable_buff_names(&effects), ["fortify", virulence]);
        assert_eq!(buff_source_name(&skills, 0x97c9_8009), Some("RallyingCry"));
        assert_eq!(
            buff_source_name(&skills, 0x3e4b_8402),
            Some("IntimidatingCry")
        );
        let rallying = Some((skills.as_slice(), "RallyingCry"));
        let intimidating = Some((skills.as_slice(), "IntimidatingCry"));
        assert_eq!(
            effect_stacks(&effects, EXERTED_ATTACKS_BUFF, rallying),
            Some(5)
        );
        assert_eq!(
            effect_stacks(&effects, EXERTED_ATTACKS_BUFF, intimidating),
            Some(2)
        );
        effects.remove(3);
        assert_eq!(
            effect_stacks(&effects, EXERTED_ATTACKS_BUFF, intimidating),
            Some(0)
        );
        effects.push(effect(EXERTED_ATTACKS_BUFF, Some(1), 0));
        assert_eq!(
            effect_stacks(&effects, EXERTED_ATTACKS_BUFF, intimidating),
            None
        );
        effects.push(effect(virulence, None, 0));
        assert_eq!(effect_stacks(&effects, virulence, None), None);
        assert_eq!(
            effect_stacks(
                &[effect("corrupted_blood", Some(5), 0)],
                "corrupted_blood",
                None
            ),
            Some(5)
        );
        assert_eq!(
            effect_stacks(
                &[effect("corrupted_blood", Some(100), 0)],
                "corrupted_blood",
                None
            ),
            None
        );
    }

    #[test]
    fn source_filter_counts_only_matching_deployments_in_a_mixed_army() {
        let skill = |name: &str, source| DeploymentSkill {
            name: name.into(),
            packed_id: u32::from(source),
            source,
            tags: None,
        };
        let mut skills = vec![
            skill("RaiseSpectre", 0x8004),
            skill("Sentinel", 0xa302),
            skill("SummonHarbingerOfBrutalityUber", 0xa397),
        ];
        let counts = BTreeMap::from([
            (
                Deployment {
                    source: 0x8004,
                    kind: 0,
                },
                3,
            ),
            (
                Deployment {
                    source: 0xa302,
                    kind: 35,
                },
                1,
            ),
            (
                Deployment {
                    source: 0xa397,
                    kind: 60,
                },
                1,
            ),
        ]);
        for (name, expected) in [
            ("RaiseSpectre", 3),
            ("Sentinel", 1),
            ("summonharbingerofbrutalityuber", 1),
        ] {
            let sources = deployment_sources(&skills, name).unwrap();
            assert_eq!(count_deployments(&counts, &sources), expected);
            assert_eq!(count_deployments(&BTreeMap::new(), &sources), 0);
        }
        assert!(deployment_sources(&skills, "AnimateWeapon").is_none());
        skills.push(skill("AnotherSkill", 0xa397));
        assert!(deployment_sources(&skills, "SummonHarbingerOfBrutalityUber").is_none());
    }
}
