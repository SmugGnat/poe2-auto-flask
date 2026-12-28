//! Shared read-only rule observations and dispatch scheduling.
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::time::{Duration, Instant};

pub use poe2::flasks::FLASK_SLOT_NAMES as POE2_FLASK_SLOT_NAMES;

use crate::action::ActionKind;
use crate::action::{dispatch_rule, ActionRequest, Dispatch, DispatchError};
use crate::area::AreaInfo;
use crate::enemy_buffs::EnemyBuffs;
use crate::game::Game;
pub use crate::game_state::MovementState;
use crate::game_state::{LiveVitals, VitalPool};
use crate::input::monitor::{InputCapture, InputFrame};
use crate::input::{AutomationKey, KeyBinding};
use crate::movement::{RunTracker, SAMPLE_MAX_GAP};
use crate::poe1::{
    activation::ActivationGuard,
    buffs::{fortification_count, stack_stat_id, Effect, EffectsSnapshot, EXERTED_ATTACKS_BUFF},
    flasks::{FlaskSnapshot, FLASK_SLOT_COUNT},
    movement::RUN_ANIMATION_ID,
    nearby::NearbySnapshot,
    offering::{Deployment, OwnedBuffRead, OwnedEntities},
    skills::{DeploymentSkill, NamedSkills, SkillReadiness as Poe1Readiness},
    types::FlaskType,
};
use crate::poe2;
use crate::process::Process;
use crate::rules::{
    stack_buff_id, Branch, Condition, Field, Match, MovementGate, MovementMode, RuleSettings,
    FORTIFICATION_BUFF,
};
use crate::session::GameSession;

pub(crate) mod channel;

#[derive(Default)]
pub(crate) struct RuleRuntime {
    channel: Option<channel::Channel>,
    settings: RuleSettings,
    keys: Vec<Vec<Option<KeyBinding>>>,
    last_dispatch: BTreeMap<u32, Instant>,
    needs_movement: bool,
    run_tracker: RunTracker,
    movement: Option<MovementSample>,
    input: Option<InputCapture>,
    input_frame: Option<InputFrame>,
    input_paused: bool,
    input_keys: Vec<KeyBinding>,
    input_retry: Option<Instant>,
}

impl RuleRuntime {
    pub(crate) fn load(
        &mut self,
        settings: &RuleSettings,
        profile_switched: bool,
    ) -> io::Result<()> {
        if profile_switched || self.settings != *settings {
            self.stop_channel();
        }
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
        self.input = None;
        self.input_paused = true;
        self.input_retry = None;
        self.input_keys = settings
            .rules
            .iter()
            .filter(|rule| settings.enabled && rule.enabled)
            .flat_map(|rule| &rule.branches)
            .flat_map(|branch| &branch.groups)
            .flat_map(|group| &group.conditions)
            .filter(|condition| condition.field == Field::Input)
            .filter_map(|condition| condition.input.as_ref())
            .map(|input| KeyBinding::parse_input(&input.key))
            .collect::<io::Result<Vec<_>>>()?;
        self.input_keys.sort_unstable();
        self.input_keys.dedup();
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

    pub(crate) fn observe_input(&mut self, pid: u32, armed: bool) {
        self.input_frame = None;
        if !armed || self.input_keys.is_empty() {
            self.input = None;
            self.input_paused = true;
            self.input_retry = None;
            return;
        }
        if self
            .input
            .as_ref()
            .is_some_and(|capture| !capture.is_healthy())
        {
            self.input = None;
            self.input_retry = Some(Instant::now() + Duration::from_secs(5));
        }
        if self.input.is_none() && self.input_retry.is_none_or(|at| Instant::now() >= at) {
            match InputCapture::new(pid, self.input_keys.clone()) {
                Ok(capture) => {
                    self.input = Some(capture);
                    self.input_retry = None;
                }
                Err(error) => {
                    eprintln!("Input conditions unavailable: {error}");
                    self.input_retry = Some(Instant::now() + Duration::from_secs(5));
                }
            }
        }
        // Advance every engine tick, including ticks used by built-in actions.
        // A press cannot queue behind another action or an unavailable game state.
        self.input_frame = self.input.as_mut().and_then(InputCapture::frame);
    }

    pub(crate) fn reset_conditions(&mut self) {
        self.stop_channel();
        self.input_frame = None;
        self.reset_movement();
        if !self.input_paused {
            if let Some(input) = self.input.as_mut() {
                input.reset();
            }
        }
        self.input_paused = true;
    }

    fn resume_input(&mut self) {
        if self.input_paused {
            // Chat/death/area pauses cannot carry a press into a valid tick.
            self.input_frame = None;
            if let Some(input) = self.input.as_mut() {
                input.reset();
            }
            self.input_paused = false;
        }
    }

    pub(crate) fn discard_input_edges(&mut self) {
        self.input_frame = None;
        if let Some(input) = self.input.as_mut() {
            input.discard_edges();
        }
    }

    pub(crate) fn needs_movement(&self) -> bool {
        self.needs_movement
    }

    pub(crate) fn sample_movement(&mut self, animation: Option<i32>, now: Instant) {
        self.sample_movement_state(animation.map(poe1_movement), now);
    }

    pub(crate) fn sample_movement_state(&mut self, state: Option<MovementState>, now: Instant) {
        let running_for = self
            .run_tracker
            .running_for(state == Some(MovementState::Running), now);
        self.movement = state.map(|state| MovementSample { state, running_for });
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
        if !self.active() {
            return Ok(None);
        }
        self.resume_input();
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
        let input = self.input_frame.clone();
        let mut observation = Observation::new(game, process, session, vitals, area);
        observation.input = input.clone();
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
                            reserved.contains(&key)
                                || (!branch.action.input && !skill_allowed(&branch.action.skill))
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
                    } else if branch.action.input {
                        ActionRequest::input(key?)
                    } else {
                        let key = key?;
                        if observation.readiness(&branch.action.skill)
                            != Some(SkillReadiness::Usable)
                        {
                            return None;
                        }
                        if branch.action.hold
                            && observation.channelled(&branch.action.skill) != Some(true)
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
            dispatch_rule(process, action, branch.action.hold, || {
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
                    ActionKind::Skill | ActionKind::Input => false,
                };
                let mut fresh = Observation::new(game, process, session, vitals, area);
                fresh.input = input
                    .as_ref()
                    .and_then(|frame| self.input.as_ref()?.refresh(frame));
                fresh.effects = Some(Some(effects));
                if (branch.action.hold && fresh.channelled(&branch.action.skill) != Some(true))
                    || branch.evaluate(|condition| fresh.read(condition)) != Match::Yes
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
                fresh.input = input
                    .as_ref()
                    .and_then(|frame| self.input.as_ref()?.refresh(frame));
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
                            state: poe1_movement(id),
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
                validated: ((vitals, flasks), held),
            } => {
                self.last_dispatch.insert(id, sent_at);
                if let Some(held) = held {
                    self.channel = Some(channel::Channel::new(
                        id,
                        branch.clone(),
                        action.binding,
                        area.clone(),
                        None,
                        held,
                        input.as_ref(),
                    ));
                }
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
                        sent_at,
                        vitals,
                    }))
                } else {
                    if action.kind == ActionKind::Input {
                        return Ok(Some(RuleDispatch::Input));
                    }
                    Ok(Some(RuleDispatch::Skill {
                        name: branch.action.skill.clone(),
                        sent_at,
                    }))
                }
            }
        }
    }

    pub(crate) fn tick_poe2(&mut self, context: Poe2RuleTick<'_>) -> Result<(), DispatchError> {
        let Poe2RuleTick {
            process,
            session,
            vitals,
            area,
            bindings,
            mut flasks,
            now,
        } = context;
        if !self.active() {
            return Ok(());
        }
        self.resume_input();
        let poe2::bindings::GameBindings::Keyboard {
            life,
            mana,
            skills: keys,
            ..
        } = bindings.current()
        else {
            return Ok(());
        };
        let flask_keys = [*life, *mana];
        let input = self.input_frame.clone();
        let mut sample = Observation::new(Game::Poe2, process, session, vitals, area);
        sample.input = input.clone();
        let candidate = self
            .settings
            .rules
            .iter()
            .zip(&self.keys)
            .filter(|(rule, _)| rule.enabled)
            .find_map(|(rule, keys_for_rule)| {
                rule.branches
                    .iter()
                    .zip(keys_for_rule)
                    .find_map(|(branch, &key)| {
                        let elapsed = self
                            .last_dispatch
                            .get(&rule.id)
                            .map_or(Duration::MAX, |last| now.saturating_duration_since(*last));
                        if elapsed < Duration::from_millis(u64::from(branch.action.interval_ms))
                            || key.is_some_and(|key| flask_keys.contains(&key))
                            || movement_matches(branch.action.movement, self.movement) != Match::Yes
                        {
                            return None;
                        }
                        let action = if let Some(number) = branch.action.flask_slot {
                            let slot = usize::from(number.checked_sub(1)?);
                            let key = *flask_keys.get(slot)?;
                            if !flasks.ready(slot, vitals) {
                                return None;
                            }
                            ActionRequest::flask(slot, key)
                        } else if branch.action.input {
                            ActionRequest::input(key?)
                        } else {
                            ActionRequest::skill(key?)
                        };
                        if branch.evaluate(|condition| sample.read(condition)) != Match::Yes {
                            return None;
                        }
                        if branch.action.hold
                            && sample.channelled(&branch.action.skill) != Some(true)
                        {
                            return None;
                        }
                        if action.kind == ActionKind::Skill {
                            let index = poe2::hotbar::binding_index(keys, action.binding)?;
                            if sample.poe2_skill_readiness(&branch.action.skill, Some(index))
                                != Some(SkillReadiness::Usable)
                            {
                                return None;
                            }
                        }
                        Some((rule.id, &rule.name, branch, action))
                    })
            });
        let Some((id, name, branch, action)) = candidate else {
            return Ok(());
        };
        let result = dispatch_rule(process, action, branch.action.hold, || {
            let probe = session.poe2_probe()?;
            let fresh_vitals = poe2::sample_vitals(process, probe)?;
            if fresh_vitals.health.current <= 0
                || !bindings.is_current()
                || poe2::hotbar::chat_active(process, probe)?
            {
                return Ok(None);
            }
            let current_area = poe2::area::resolve_area_info(process, probe)?;
            if current_area != *area {
                return Ok(None);
            }
            let effects = poe2::buffs::player_effects(process, probe)?;
            if effects.grace_period() != Some(false) {
                return Ok(None);
            }
            let mut fresh = Observation::new(Game::Poe2, process, session, fresh_vitals, area);
            fresh.input = input
                .as_ref()
                .and_then(|frame| self.input.as_ref()?.refresh(frame));
            fresh.poe2.effects = Some(Some(effects));
            if branch.evaluate(|condition| fresh.read(condition)) != Match::Yes {
                return Ok(None);
            }
            let weapon_set = match action.kind {
                ActionKind::Skill => {
                    let probe = fresh.session.poe2_probe()?;
                    let Some(weapon_set) = fresh.poe2.weapon_set(process, probe) else {
                        return Ok(None);
                    };
                    Some(weapon_set)
                }
                ActionKind::Flask { .. } | ActionKind::Input => None,
            };
            let probe = fresh.session.poe2_probe()?;
            if branch.action.movement.enabled {
                let running_for = self
                    .movement
                    .filter(|_| now.elapsed() <= SAMPLE_MAX_GAP)
                    .and_then(|sample| sample.running_for);
                let movement = poe2::movement::read(process, probe)
                    .ok()
                    .map(|state| MovementSample { state, running_for });
                if movement_matches(branch.action.movement, movement) != Match::Yes {
                    self.run_tracker.reset();
                    self.movement = None;
                    return Ok(None);
                }
            }
            let final_vitals = poe2::sample_vitals(process, probe)?;
            fresh.poe2.refresh_action();
            if final_vitals.health.current <= 0
                || !bindings.is_current()
                || weapon_set.is_some_and(|set| fresh.poe2.weapon_set(process, probe) != Some(set))
                || poe2::hotbar::chat_active(process, probe)?
            {
                return Ok(None);
            }
            fresh.vitals = final_vitals;
            fresh.input = input
                .as_ref()
                .and_then(|frame| self.input.as_ref()?.refresh(frame));
            if branch.evaluate(|condition| fresh.read(condition)) != Match::Yes {
                return Ok(None);
            }
            let mut flask = None;
            let ready = match action.kind {
                ActionKind::Skill => {
                    poe2::hotbar::binding_index(keys, action.binding).is_some_and(|index| {
                        fresh.poe2_skill_readiness(&branch.action.skill, Some(index))
                            == Some(SkillReadiness::Usable)
                            && fresh.poe2_skills().and_then(|skills| skills.weapon_set())
                                == weapon_set
                    })
                }
                ActionKind::Input => true,
                ActionKind::Flask { slot } => {
                    flask =
                        flasks.verify(process, fresh.session.poe2_probe()?, slot, final_vitals)?;
                    flask.is_some()
                }
            };
            let channelled =
                !branch.action.hold || fresh.channelled(&branch.action.skill) == Some(true);
            let position = if branch.action.hold && branch.action.movement.enabled {
                Some(poe2::movement::position(
                    process,
                    fresh.session.poe2_probe()?,
                )?)
            } else {
                None
            };
            Ok((ready && channelled).then_some((weapon_set, position, flask)))
        });
        if matches!(result, Err(DispatchError::Input(_))) {
            if let ActionKind::Flask { slot } = action.kind {
                flasks.mark_input_error(slot);
            }
            self.last_dispatch.insert(id, Instant::now());
        }
        if let Dispatch::Sent {
            sent_at,
            validated: ((weapon_set, position, flask), held),
        } = result?
        {
            if let (ActionKind::Flask { slot }, Some(reading)) = (action.kind, flask) {
                flasks.mark_fired(slot, sent_at, reading);
            }
            if let Some(held) = held {
                self.channel = Some(
                    channel::Channel::new(
                        id,
                        branch.clone(),
                        action.binding,
                        area.clone(),
                        weapon_set,
                        held,
                        input.as_ref(),
                    )
                    .with_position(position),
                );
            }
            self.last_dispatch.insert(id, sent_at);
            println!("Rule {name} -> {}", action.binding.label());
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct MovementSample {
    state: MovementState,
    running_for: Option<Duration>,
}

fn poe1_movement(animation: i32) -> MovementState {
    if animation == RUN_ANIMATION_ID {
        MovementState::Running
    } else {
        MovementState::NotRunning
    }
}

fn movement_matches(gate: MovementGate, sample: Option<MovementSample>) -> Match {
    if !gate.enabled {
        return Match::Yes;
    }
    let Some(sample) = sample else {
        return Match::Unavailable;
    };
    match (gate.mode, sample.state) {
        (
            MovementMode::NotMoving,
            MovementState::Idle | MovementState::SprintEnding | MovementState::NotRunning,
        ) => Match::Yes,
        (MovementMode::Moving, MovementState::Running) => {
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

pub(crate) struct Poe2RuleTick<'a> {
    pub process: &'a Process,
    pub session: &'a mut GameSession,
    pub vitals: LiveVitals,
    pub area: &'a AreaInfo,
    pub bindings: &'a poe2::bindings::BindingManager,
    pub flasks: poe2::automation::RuleFlasks<'a>,
    pub now: Instant,
}

pub(crate) enum RuleDispatch {
    Input,
    Skill {
        name: String,
        sent_at: Instant,
    },
    Flask {
        slot: usize,
        kind: FlaskType,
        sent_at: Instant,
        vitals: LiveVitals,
    },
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

enum NearbyReading {
    Poe1(NearbySnapshot),
    Poe2(poe2::entities::Nearby),
}

pub(crate) struct OwnedReading {
    count: usize,
    buffs: BTreeSet<String>,
    buff_counts: BTreeMap<String, usize>,
}

impl From<OwnedEntities> for OwnedReading {
    fn from(value: OwnedEntities) -> Self {
        Self {
            count: value.count,
            buffs: value.buffs,
            buff_counts: value.buff_counts,
        }
    }
}

impl From<poe2::entities::Owned> for OwnedReading {
    fn from(value: poe2::entities::Owned) -> Self {
        Self {
            count: value.count,
            buffs: value.buff_counts.keys().cloned().collect(),
            buff_counts: value.buff_counts,
        }
    }
}

pub(crate) struct Observation<'a> {
    input: Option<InputFrame>,
    game: Game,
    process: &'a Process,
    session: &'a mut GameSession,
    vitals: LiveVitals,
    area: &'a AreaInfo,
    effects: Option<Option<EffectsSnapshot>>,
    poe2: poe2::observations::Observations,
    stack_stats: Option<Option<BTreeMap<u32, i32>>>,
    nearby: Option<Option<NearbyReading>>,
    nearby_error: Option<String>,
    enemy_buffs: BTreeMap<(u16, u8), Result<EnemyBuffs, String>>,
    owned_count: Option<Option<usize>>,
    owned_distances: BTreeMap<String, Result<Vec<f32>, String>>,
    entity_buff_read: OwnedBuffRead,
    owned_buffs: Option<Option<OwnedReading>>,
    deployment_skills: Option<Option<Vec<DeploymentSkill>>>,
    deployments: Option<Option<BTreeMap<Deployment, usize>>>,
    deployment_buffs: BTreeMap<Vec<u16>, Option<OwnedReading>>,
    skills: Option<Option<NamedSkills>>,
}

impl<'a> Observation<'a> {
    fn channelled(&mut self, id: &str) -> Option<bool> {
        match self.game {
            Game::Poe1 => {
                let entries = self
                    .session
                    .poe1_deployment_skills(self.process, true)
                    .ok()?;
                let mut entries = entries
                    .iter()
                    .filter(|skill| skill.name.eq_ignore_ascii_case(id));
                let first = entries.next()?;
                entries
                    .next()
                    .is_none()
                    .then_some(first.tags.as_ref()?.channelled)
            }
            Game::Poe2 => {
                self.poe2_skills()?;
                let skill = self.poe2.skills.as_ref()?.as_ref()?.find(id).ok()??;
                self.session.poe2_channelled(self.process, skill).ok()
            }
        }
    }

    pub(crate) fn new(
        game: Game,
        process: &'a Process,
        session: &'a mut GameSession,
        vitals: LiveVitals,
        area: &'a AreaInfo,
    ) -> Self {
        Self {
            input: None,
            game,
            process,
            session,
            vitals,
            area,
            effects: None,
            poe2: Default::default(),
            stack_stats: None,
            nearby: None,
            nearby_error: None,
            enemy_buffs: BTreeMap::new(),
            owned_count: None,
            owned_distances: BTreeMap::new(),
            entity_buff_read: OwnedBuffRead::Names,
            owned_buffs: None,
            deployment_skills: None,
            deployments: None,
            deployment_buffs: BTreeMap::new(),
            skills: None,
        }
    }

    fn nearby(&mut self) -> Option<&NearbyReading> {
        if self.nearby.is_none() {
            let reading = match self.game {
                Game::Poe1 => self
                    .session
                    .poe1_nearby(self.process)
                    .map(NearbyReading::Poe1),
                Game::Poe2 => self
                    .session
                    .poe2_probe()
                    .and_then(|probe| poe2::entities::nearby(self.process, probe))
                    .map(NearbyReading::Poe2),
            };
            self.nearby = Some(match reading {
                Ok(snapshot) => Some(snapshot),
                Err(error) => {
                    self.nearby_error = Some(error.to_string());
                    None
                }
            });
        }
        self.nearby.as_ref()?.as_ref()
    }

    fn enemy_buffs(&mut self, radius: u16, rarity: u8) -> Option<&EnemyBuffs> {
        if self.game == Game::Poe2 {
            return match self.nearby()? {
                NearbyReading::Poe2(snapshot) => Some(&snapshot.buffs),
                _ => None,
            };
        }
        self.enemy_buffs
            .entry((radius, rarity))
            .or_insert_with(|| {
                self.session
                    .poe1_enemy_buffs(self.process, radius, rarity)
                    .map_err(|error| error.to_string())
            })
            .as_ref()
            .ok()
    }

    fn effects(&mut self) -> Option<&EffectsSnapshot> {
        self.effects
            .get_or_insert_with(|| self.session.poe1_effects(self.process).ok().cloned())
            .as_ref()
    }

    fn poe2_effect_sample(&mut self) -> Option<&poe2::buffs::EffectsSnapshot> {
        self.poe2.effect_sample(self.process, self.session)
    }

    fn poe2_skills(&mut self) -> Option<&poe2::skills::Skills> {
        self.poe2.skills(self.process, self.session)
    }

    fn poe2_command_cooldown(
        &mut self,
        id: &str,
    ) -> Option<&Result<Option<poe2::commands::CommandCooldown>, String>> {
        self.poe2.command_cooldown(self.process, self.session, id)
    }

    fn poe2_uses_remaining(&mut self, id: &str) -> Option<u32> {
        self.poe2.uses_remaining(self.process, self.session, id)
    }

    fn poe2_stored_use_names(&mut self) -> Option<Vec<String>> {
        self.poe2.stored_use_names(self.process, self.session)
    }

    fn poe2_ammo_remaining(&mut self, id: &str) -> Option<u32> {
        self.poe2.ammo_remaining(self.process, self.session, id)
    }

    fn poe2_ammo_names(&mut self) -> Option<Vec<String>> {
        self.poe2.ammo_names(self.process, self.session)
    }

    fn poe2_glory_counter(&mut self, id: &str) -> Option<poe2::glory::Counter> {
        self.poe2.glory_counter(self.process, self.session, id)
    }

    fn poe2_glory_names(&mut self) -> Option<Vec<String>> {
        self.poe2.glory_names(self.process, self.session)
    }

    fn poe2_power_counter(
        &mut self,
        id: &str,
    ) -> Option<&Result<poe2::monster_power::Counter, String>> {
        self.poe2.power_counter(self.process, self.session, id)
    }

    fn poe2_power_names(&mut self) -> Option<Vec<String>> {
        self.poe2.power_names(self.process, self.session)
    }

    fn poe2_combo_names(&mut self) -> Option<Vec<String>> {
        self.poe2.combo_names(self.process, self.session)
    }

    fn poe2_hotbar(&mut self) -> Option<&poe2::hotbar::Hotbar> {
        self.poe2.hotbar(self.process, self.session)
    }

    fn poe2_requirements(
        &mut self,
        id: &str,
    ) -> Option<&Result<poe2::requirements::SkillRequirements, String>> {
        self.poe2.requirements(self.process, self.session, id)
    }

    fn poe2_combo(&mut self, id: &str) -> Option<&poe2::combo::Combo> {
        self.poe2.combo(self.process, self.session, id)
    }

    fn poe2_ward(&mut self) -> Option<VitalPool> {
        self.poe2.ward(self.process, self.session)
    }

    fn poe2_ward_cost(&mut self, id: &str) -> Option<u32> {
        self.poe2.ward_cost(self.process, self.session, id)
    }

    fn poe2_resource(&mut self, name: &str) -> Option<u16> {
        self.poe2.resource(self.process, self.session, name)
    }

    fn poe2_stacks(&mut self, buff: &str, source: &str) -> Option<u16> {
        self.poe2.stacks(self.process, self.session, buff, source)
    }

    fn read_owned(&mut self, read: OwnedBuffRead) -> Option<OwnedReading> {
        match self.game {
            Game::Poe1 => self
                .session
                .poe1_owned_entities(self.process, read, None)
                .ok()
                .map(Into::into),
            Game::Poe2 => poe2::entities::owned(
                self.process,
                self.session.poe2_probe().ok()?,
                !matches!(read, OwnedBuffRead::Skip),
            )
            .ok()
            .map(Into::into),
        }
    }

    fn owned_distance_count(&mut self, condition: &Condition) -> Option<f64> {
        let key = condition.entity_skill.to_ascii_lowercase();
        if !self.owned_distances.contains_key(&key) {
            let source = &condition.entity_skill;
            let reading = (|| -> io::Result<Vec<f32>> {
                match self.game {
                    Game::Poe1 => {
                        let sources = if source.is_empty() {
                            None
                        } else {
                            Some(
                                deployment_sources(
                                    self.deployment_skills().ok_or_else(|| {
                                        io::Error::other("PoE1 source skills unavailable")
                                    })?,
                                    source,
                                )
                                .ok_or_else(|| {
                                    io::Error::other("PoE1 owned source skill unavailable")
                                })?,
                            )
                        };
                        self.session
                            .poe1_owned_distances(self.process, sources.as_deref())
                    }
                    Game::Poe2 => {
                        let sources = if source.is_empty() {
                            None
                        } else {
                            Some(
                                self.poe2_skills()
                                    .ok_or_else(|| {
                                        io::Error::other("PoE2 source skills unavailable")
                                    })?
                                    .deployment_sources(source)?,
                            )
                        };
                        poe2::entities::owned_distances(
                            self.process,
                            self.session.poe2_probe()?,
                            sources.as_ref(),
                        )
                    }
                }
            })();
            self.owned_distances
                .insert(key.clone(), reading.map_err(|error| error.to_string()));
        }
        condition
            .distance
            .count(
                self.owned_distances.get(&key)?.as_ref().ok()?,
                condition.radius,
            )
            .map(|count| count as f64)
    }

    fn owned_buffs(&mut self) -> Option<&OwnedReading> {
        if self.owned_buffs.is_none() {
            let sample = self.read_owned(self.entity_buff_read);
            if let Some(sample) = &sample {
                self.owned_count = Some(Some(sample.count));
            }
            self.owned_buffs = Some(sample);
        }
        self.owned_buffs.as_ref()?.as_ref()
    }

    fn deployment_skills(&mut self) -> Option<&[DeploymentSkill]> {
        if self.game != Game::Poe1 {
            return None;
        }
        self.deployment_skills
            .get_or_insert_with(|| {
                self.session
                    .poe1_deployment_skills(self.process, false)
                    .ok()
            })
            .as_deref()
    }

    fn deployments(&mut self) -> Option<&BTreeMap<Deployment, usize>> {
        if self.game != Game::Poe1 {
            return None;
        }
        self.deployments
            .get_or_insert_with(|| self.session.poe1_deployment_counts(self.process).ok())
            .as_ref()
    }

    fn poe2_owned_skill(&mut self, skill: &str, read_buffs: bool) -> Option<&OwnedReading> {
        self.poe2
            .owned_skill(self.process, self.session, skill, read_buffs)
    }

    fn entity_buffs(&mut self, skill: &str) -> Option<&OwnedReading> {
        if skill.is_empty() {
            return self.owned_buffs();
        }
        if self.game == Game::Poe2 {
            return self.poe2_owned_skill(skill, true);
        }
        let sources = deployment_sources(self.deployment_skills()?, skill)?;
        self.deployment_buffs
            .entry(sources)
            .or_insert_with_key(|sources| {
                self.session
                    .poe1_owned_entities(self.process, self.entity_buff_read, Some(sources))
                    .ok()
                    .map(Into::into)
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
                .poe2_effect_sample()?
                .effects
                .iter()
                .filter_map(|effect| effect.definition_name.clone())
                .collect(),
        };
        names.sort_unstable();
        names.dedup();
        Some(names)
    }

    pub(crate) fn readiness(&mut self, id: &str) -> Option<SkillReadiness> {
        match self.game {
            Game::Poe1 => Some(match self.skills()?.readiness(id) {
                Poe1Readiness::NotFound => SkillReadiness::NotFound,
                Poe1Readiness::NotUsable => SkillReadiness::NotUsable,
                Poe1Readiness::Ambiguous => SkillReadiness::Ambiguous,
                Poe1Readiness::Usable => SkillReadiness::Usable,
            }),
            Game::Poe2 => self.poe2_skill_readiness(id, None),
        }
    }

    fn poe2_skill_readiness(&mut self, id: &str, binding: Option<usize>) -> Option<SkillReadiness> {
        self.poe2
            .skill_readiness(self.process, self.session, id, binding)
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
            Field::Input => self.input.as_ref()?.read(condition.input.as_ref()?),
            Field::Life
            | Field::Mana
            | Field::Shield
            | Field::Ward
            | Field::LifePercent
            | Field::ManaPercent
            | Field::ShieldPercent
            | Field::WardPercent => {
                let pool = match field {
                    Field::Life | Field::LifePercent => Some(self.vitals.health),
                    Field::Mana | Field::ManaPercent => self.vitals.mana,
                    Field::Ward | Field::WardPercent => self.poe2_ward(),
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
                    Field::LifePercent
                    | Field::ManaPercent
                    | Field::ShieldPercent
                    | Field::WardPercent => {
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
                Game::Poe2 => {
                    let sample = self.poe2_effect_sample()?;
                    let reading = buff_value(
                        condition,
                        sample.effects.iter().filter_map(|effect| {
                            Some((effect.definition_name.as_deref()?, effect.time_left))
                        }),
                    )?;
                    if sample.effects.len() == sample.status_effect_count
                        || (field == Field::PlayerBuff && reading == 1.0)
                    {
                        Some(reading)
                    } else {
                        None
                    }
                }
            },
            Field::Rage => self.poe2_resource("rage").map(f64::from),
            Field::HitEnemyRecently => {
                boolean(self.poe2.hit_enemy_recently(self.process, self.session)?)
            }
            Field::WeaponSet => self
                .poe2
                .weapon_set(self.process, self.session.poe2_probe().ok()?)
                .map(|set| f64::from(set + 1)),
            Field::Darkness => self
                .poe2
                .darkness(self.process, self.session)
                .as_ref()
                .ok()
                .map(|counter| f64::from(counter.current)),
            Field::BuffStacks => match self.game {
                Game::Poe1 => self.buff_stacks(&condition.id, &condition.source_skill),
                Game::Poe2 => self.poe2_stacks(&condition.id, &condition.source_skill),
            }
            .map(f64::from),
            Field::ExertedAttacks => self
                .buff_stacks(EXERTED_ATTACKS_BUFF, &condition.id)
                .map(f64::from),
            Field::SkillCombo => self.poe2_combo(&condition.id)?.current.map(f64::from),
            Field::SkillAmmo => self.poe2_ammo_remaining(&condition.id).map(f64::from),
            Field::SkillGlory => self
                .poe2_glory_counter(&condition.id)
                .map(|counter| f64::from(counter.current)),
            Field::SkillMonsterPower => self
                .poe2_power_counter(&condition.id)?
                .as_ref()
                .ok()
                .map(|counter| counter.current),
            Field::SkillUsesRemaining => match self.game {
                Game::Poe1 => self.skills()?.uses_remaining(&condition.id),
                Game::Poe2 => self.poe2_uses_remaining(&condition.id),
            }
            .map(f64::from),
            Field::NearbyEnemies | Field::NearbyCorpses => {
                if field == Field::NearbyEnemies && condition.enemy_buff.enabled {
                    return self
                        .enemy_buffs(condition.radius, condition.rarity)
                        .map(|buffs| {
                            buffs.count(condition.radius, condition.rarity, &condition.enemy_buff)
                                as f64
                        });
                }
                let snapshot = self.nearby()?;
                let radius = f32::from(condition.radius);
                let count = match (snapshot, field) {
                    (NearbyReading::Poe1(snapshot), Field::NearbyEnemies) => snapshot
                        .counts_at(radius)
                        .get(usize::from(condition.rarity)..)?
                        .iter()
                        .sum::<usize>(),
                    (NearbyReading::Poe2(snapshot), Field::NearbyEnemies) => {
                        snapshot.enemies_at(radius, condition.rarity)
                    }
                    (NearbyReading::Poe1(snapshot), _) => snapshot.corpses_at(radius),
                    (NearbyReading::Poe2(snapshot), _) => snapshot.corpses_at(radius),
                };
                Some(count as f64)
            }
            Field::SkillPresent if self.game == Game::Poe2 => {
                boolean(self.poe2_skills()?.present(&condition.id))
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
            Field::OwnedEntityCount if condition.distance.enabled => {
                self.owned_distance_count(condition)
            }
            Field::OwnedEntityCount
                if self.game == Game::Poe2 && !condition.entity_skill.is_empty() =>
            {
                Some(self.poe2_owned_skill(&condition.entity_skill, false)?.count as f64)
            }
            Field::OwnedEntityCount if !condition.entity_skill.is_empty() => {
                let sources =
                    deployment_sources(self.deployment_skills()?, &condition.entity_skill)?;
                let count = count_deployments(self.deployments()?, &sources);
                Some(count as f64)
            }
            Field::OwnedEntityCount => {
                if self.owned_count.is_none() {
                    self.owned_count = Some(
                        self.read_owned(OwnedBuffRead::Skip)
                            .map(|state| state.count),
                    );
                }
                self.owned_count.flatten().map(|count| count as f64)
            }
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
    SkillBinding,
    WeaponSets,
    Flasks,
    Buffs,
    StackableBuffs,
    EnemyBuffs,
    EntityBuffs,
    EntitySkills,
    BuffSkills,
    Skills,
    StoredUseSkills,
    ComboSkills,
    AmmoSkills,
    GlorySkills,
    MonsterPowerSkills,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillReadiness {
    NotFound,
    NotUsable,
    Ambiguous,
    Usable,
}

#[derive(Debug)]
pub enum RuleInspection {
    DryRun {
        conditions: Vec<Vec<Option<f64>>>,
        outcome: Match,
        readiness: Option<SkillReadiness>,
        channelled: Option<bool>,
        movement: Option<MovementInspection>,
        flask: Option<FlaskInspection>,
        deployments: Option<String>,
        counters: Option<String>,
        skill_bar: Option<String>,
        skill_key: Option<SkillKeyInspection>,
        nearby: Option<String>,
        entity_buffs: Vec<OwnedBuffInspection>,
    },
    Buffs(Option<Vec<String>>),
    Skills {
        observed: Option<Vec<String>>,
        hotbar: Vec<String>,
    },
    Flasks(Option<Vec<String>>),
    ThirdWeaponSet(bool),
    SkillBinding {
        binding: Option<KeyBinding>,
        channelled: Option<bool>,
    },
}

#[derive(Debug)]
pub struct MovementInspection {
    pub state: Option<MovementState>,
    pub outcome: Match,
}

#[derive(Debug)]
pub struct SkillKeyInspection {
    pub matches: bool,
    pub suggested: Option<KeyBinding>,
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

fn poe2_flask_labels(charges: &poe2::flasks::FlaskChargeSnapshot) -> Vec<String> {
    poe2::flasks::FLASK_SLOT_NAMES
        .iter()
        .enumerate()
        .map(|(slot, name)| {
            if charges.slots[slot].is_some() {
                format!("Flask {} · {name}", slot + 1)
            } else {
                format!("Flask {} · {name} (Empty)", slot + 1)
            }
        })
        .collect()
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
    if game == Game::Poe2 {
        let Some(slot) = number
            .checked_sub(1)
            .map(usize::from)
            .filter(|&slot| slot < poe2::flasks::FLASK_SLOT_NAMES.len())
        else {
            result.status = "Choose PoE2 flask slot 1 or 2";
            return result;
        };
        let name = poe2::flasks::FLASK_SLOT_NAMES[slot];
        result.label = format!("Flask {number} · {name}");
        result.binding = poe2::bindings::BindingManager::load()
            .ok()
            .and_then(|manager| match manager.current() {
                poe2::bindings::GameBindings::Keyboard { life, mana, .. } => {
                    Some([*life, *mana][slot])
                }
                _ => None,
            });
        let reading = (|| {
            let probe = sample.session.poe2_probe()?;
            let inventory = poe2::flasks::resolve_flask_inventory_probe(process, probe)?;
            let charges = poe2::flasks::sample_flask_charges(process, &inventory)?;
            let mut probe = poe2::buffs::resolve_flask_lock_probe(process, probe)?;
            let locks = poe2::buffs::sample_flask_locks(process, &mut probe)?;
            Ok::<_, io::Error>((locks, charges))
        })();
        if let Ok((locks, charges)) = reading {
            if let Some(flask) = charges.slots[slot] {
                result.charges = Some(flask.current);
                result.cost = Some(flask.per_use);
            }
            let blocker = poe2::automation::rule_flask_blocker(slot, sample.vitals, locks, charges)
                .or_else(|| {
                    result
                        .binding
                        .is_none()
                        .then_some("Game binding unavailable")
                });
            result.status = blocker.unwrap_or("Flask ready");
            result.ready = blocker.is_none();
        }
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
    inspect_with_input(game, process, session, branch, request, None)
}

pub(crate) fn inspect_with_input(
    game: Game,
    process: &Process,
    session: &mut GameSession,
    branch: &Branch,
    request: InspectionRequest,
    input: Option<(InputFrame, Duration)>,
) -> io::Result<RuleInspection> {
    session.refresh(process)?;
    let vitals = session.vitals(process)?;
    let area = match game {
        Game::Poe1 => session.poe1_area(process)?.clone(),
        Game::Poe2 => crate::poe2::area::resolve_area_info(process, session.poe2_probe()?)?,
    };
    let mut sample = Observation::new(game, process, session, vitals, &area);
    sample.input = input
        .as_ref()
        .filter(|(_, age)| age.is_zero())
        .map(|(frame, _)| frame.clone());
    match request {
        InspectionRequest::WeaponSets => {
            let confirmed = game == Game::Poe2
                && sample
                    .poe2_skills()
                    .is_some_and(poe2::skills::Skills::third_weapon_set_confirmed);
            return Ok(RuleInspection::ThirdWeaponSet(confirmed));
        }
        InspectionRequest::SkillBinding => {
            let binding = (|| {
                if game != Game::Poe2 || branch.action.input || branch.action.flask_slot.is_some() {
                    return None;
                }
                let manager = poe2::bindings::BindingManager::load().ok()?;
                let keys = manager.current().skill_keys()?;
                let bar =
                    poe2::hotbar::Hotbar::read(process, sample.session.poe2_probe().ok()?).ok()?;
                bar.suggested_key(sample.poe2_skills()?, &branch.action.skill, keys)
            })();
            return Ok(RuleInspection::SkillBinding {
                binding,
                channelled: sample.channelled(&branch.action.skill),
            });
        }
        InspectionRequest::Flasks => {
            let labels = match game {
                Game::Poe1 => sample.session.poe1_flasks(process).ok().map(|flasks| {
                    (0..FLASK_SLOT_COUNT)
                        .map(|slot| flask_label(flasks, slot))
                        .collect()
                }),
                Game::Poe2 => (|| {
                    let probe = sample.session.poe2_probe().ok()?;
                    let inventory =
                        poe2::flasks::resolve_flask_inventory_probe(process, probe).ok()?;
                    let charges = poe2::flasks::sample_flask_charges(process, &inventory).ok()?;
                    Some(poe2_flask_labels(&charges))
                })(),
            };
            return Ok(RuleInspection::Flasks(labels));
        }
        InspectionRequest::Buffs => return Ok(RuleInspection::Buffs(sample.buff_names())),
        InspectionRequest::EnemyBuffs => {
            let condition = branch
                .groups
                .iter()
                .flat_map(|group| &group.conditions)
                .find(|condition| condition.field == Field::NearbyEnemies);
            return Ok(RuleInspection::Buffs(condition.and_then(|condition| {
                sample
                    .enemy_buffs(condition.radius, condition.rarity)
                    .map(|buffs| buffs.names(condition.radius, condition.rarity))
            })));
        }
        InspectionRequest::StackableBuffs => {
            return Ok(RuleInspection::Buffs(match game {
                Game::Poe1 => sample
                    .effects()
                    .map(|effects| stackable_buff_names(&effects.effects)),
                Game::Poe2 => sample.poe2_effect_sample().map(|effects| {
                    effects
                        .effects
                        .iter()
                        .filter(|effect| effect.charges.is_some_and(|charges| charges > 0))
                        .filter_map(|effect| effect.definition_name.clone())
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect()
                }),
            }));
        }
        InspectionRequest::EntityBuffs => {
            return Ok(RuleInspection::Buffs(
                sample
                    .owned_buffs()
                    .map(|entries| entries.buffs.iter().cloned().collect()),
            ));
        }
        InspectionRequest::Skills
        | InspectionRequest::BuffSkills
        | InspectionRequest::EntitySkills
        | InspectionRequest::StoredUseSkills
        | InspectionRequest::ComboSkills
        | InspectionRequest::AmmoSkills
        | InspectionRequest::GlorySkills
        | InspectionRequest::MonsterPowerSkills
        | InspectionRequest::Warcries => {
            let observed = match (game, request) {
                (Game::Poe1, InspectionRequest::Skills | InspectionRequest::BuffSkills) => {
                    sample.session.poe1_skill_ids(process).ok()
                }
                (Game::Poe2, InspectionRequest::Skills | InspectionRequest::BuffSkills) => {
                    sample.poe2_skills().map(poe2::skills::Skills::names)
                }
                (_, InspectionRequest::EntitySkills) => deployment_catalog(&mut sample),
                (Game::Poe1, InspectionRequest::StoredUseSkills) => {
                    sample.skills().map(NamedSkills::skills_with_stored_uses)
                }
                (Game::Poe2, InspectionRequest::StoredUseSkills) => sample.poe2_stored_use_names(),
                (Game::Poe2, InspectionRequest::ComboSkills) => sample.poe2_combo_names(),
                (Game::Poe2, InspectionRequest::AmmoSkills) => sample.poe2_ammo_names(),
                (Game::Poe2, InspectionRequest::GlorySkills) => sample.poe2_glory_names(),
                (Game::Poe2, InspectionRequest::MonsterPowerSkills) => sample.poe2_power_names(),
                (
                    Game::Poe1,
                    InspectionRequest::ComboSkills
                    | InspectionRequest::AmmoSkills
                    | InspectionRequest::GlorySkills
                    | InspectionRequest::MonsterPowerSkills,
                ) => None,
                (_, InspectionRequest::Warcries) => warcry_catalog(&mut sample),
                _ => unreachable!("skill catalog request"),
            };
            let hotbar = (|| {
                if game != Game::Poe2 || observed.as_ref().is_none_or(Vec::is_empty) {
                    return None;
                }
                sample.poe2_hotbar()?;
                let bar = sample.poe2.hotbar.as_ref()?.as_ref()?;
                let skills = sample.poe2.skills.as_ref()?.as_ref()?;
                Some(bar.assigned_names(skills))
            })()
            .unwrap_or_default();
            return Ok(RuleInspection::Skills { observed, hotbar });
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
        let state = match game {
            Game::Poe1 => sample
                .session
                .poe1_animation(process)
                .ok()
                .map(poe1_movement),
            Game::Poe2 => sample
                .session
                .poe2_probe()
                .ok()
                .and_then(|probe| poe2::movement::read(process, probe).ok()),
        };
        let observation = state.map(|state| MovementSample {
            state,
            running_for: None,
        });
        MovementInspection {
            state,
            outcome: movement_matches(gate, observation),
        }
    });
    let flask = branch
        .action
        .flask_slot
        .map(|slot| inspect_flask(game, process, &mut sample, slot));
    let readiness = if !branch.action.input && flask.is_none() {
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
        if game == Game::Poe2 {
            return selected_skills
                .iter()
                .map(|skill| {
                    sample.poe2_owned_skill(skill, false).map_or_else(
                        || format!("{skill} · Source or entity count unavailable"),
                        |owned| format!("{skill} · {} living owned entities", owned.count),
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
        }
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
    let mut skill_key = None;
    let skill_bar =
        (game == Game::Poe2 && !branch.action.input && branch.action.flask_slot.is_none()).then(
            || {
                let _ = sample.poe2_skills();
                let read = sample.session.poe2_probe().and_then(|probe| {
                    let skills = sample
                        .poe2
                        .skills
                        .as_ref()
                        .and_then(Option::as_ref)
                        .ok_or_else(|| io::Error::other("PoE2 Actor skill list unavailable"))?;
                    let hotbar = poe2::hotbar::Hotbar::read(process, probe)?;
                    let manager = poe2::bindings::BindingManager::load().ok();
                    let keys = manager
                        .as_ref()
                        .and_then(|bindings| bindings.current().skill_keys());
                    skill_key = keys.map(|keys| SkillKeyInspection {
                        matches: branch.action.binding().ok().flatten().is_some_and(|key| {
                            hotbar.matches_key(skills, &branch.action.skill, keys, key)
                        }),
                        suggested: hotbar.suggested_key(skills, &branch.action.skill, keys),
                    });
                    Ok(hotbar.report(skills, keys))
                });
                read.unwrap_or_else(|error| format!("Skill Bar · {error}"))
            },
        );
    let nearby = if game == Game::Poe2 {
        sample.nearby.as_ref().map(|reading| {
            if let Some(NearbyReading::Poe2(reading)) = reading {
                reading.report()
            } else {
                format!(
                    "Nearby · {}",
                    sample
                        .nearby_error
                        .as_deref()
                        .unwrap_or("Reader unavailable")
                )
            }
        })
    } else {
        None
    };
    let channelled = (!branch.action.input && branch.action.flask_slot.is_none())
        .then(|| sample.channelled(&branch.action.skill))
        .flatten();
    Ok(RuleInspection::DryRun {
        conditions,
        outcome,
        readiness,
        channelled,
        movement,
        flask,
        deployments,
        counters: {
            let mut sections: Vec<_> = counter_details(branch, &mut sample).into_iter().collect();
            for ((radius, rarity), reading) in &sample.enemy_buffs {
                if let Err(error) = reading {
                    sections.push(format!(
                        "Enemy Buffs · Within {radius} · Rarity {rarity}+ · {error}"
                    ));
                }
            }
            for (source, reading) in &sample.owned_distances {
                if let Err(error) = reading {
                    sections.push(format!(
                        "Owned Entity Distance · {} · {error}",
                        if source.is_empty() {
                            "Any Owned Entity"
                        } else {
                            source
                        }
                    ));
                }
            }
            let inputs: Vec<_> = branch
                .groups
                .iter()
                .flat_map(|group| &group.conditions)
                .filter(|condition| condition.field == Field::Input)
                .filter_map(|condition| condition.input.as_ref())
                .collect();
            if !inputs.is_empty() {
                let context = input.as_ref().map_or_else(|| "No gameplay input captured".into(), |(_, age)| if age.is_zero() { "Current gameplay input".into() } else { format!("Last gameplay sample · {} ms ago · current input unavailable while game is unfocused", age.as_millis()) });
                let lines: Vec<_> = inputs
                    .iter()
                    .map(|condition| {
                        format!(
                            "{} · {}",
                            condition.label(),
                            input.as_ref().map_or_else(
                                || "Unavailable".into(),
                                |(frame, _)| frame.describe(condition)
                            )
                        )
                    })
                    .collect();
                sections.push(format!("Input · {context}\n{}", lines.join("\n")));
            }
            (!sections.is_empty()).then(|| sections.join("\n\n"))
        },
        skill_bar,
        skill_key,
        nearby,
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
    if sample.game == Game::Poe2 {
        let mut observed = BTreeSet::new();
        let mut requested_buffs = false;
        let mut diagnostic_skills = BTreeSet::new();
        let mut diagnostic_combos = BTreeSet::new();
        if !branch.action.input
            && branch.action.flask_slot.is_none()
            && !branch.action.skill.is_empty()
        {
            diagnostic_skills.insert(branch.action.skill.as_str());
        }
        for condition in branch.groups.iter().flat_map(|group| &group.conditions) {
            requested_buffs |= condition.field.is_buff();
            if matches!(condition.field, Field::SkillCombo | Field::SkillReady) {
                diagnostic_skills.insert(condition.id.as_str());
            }
            if condition.field == Field::SkillCombo {
                diagnostic_combos.insert(condition.id.as_str());
            }
            if condition.field == Field::SkillAmmo {
                let reading = sample
                    .poe2_ammo_remaining(&condition.id)
                    .map_or_else(|| "unavailable".into(), |count| count.to_string());
                observed.insert(format!("{} · Ammo {reading}", condition.id));
            }
            if condition.field == Field::SkillGlory {
                let reading = sample.poe2_glory_counter(&condition.id).map_or_else(
                    || "unavailable".into(),
                    |counter| format!("{} · {} required", counter.current, counter.required),
                );
                observed.insert(format!("{} · Glory {reading}", condition.id));
            }
            if condition.field == Field::SkillMonsterPower {
                let reading = match sample.poe2_power_counter(&condition.id) {
                    Some(Ok(counter)) => format!(
                        "{:.2} · Radius {:.1}m · {} contributing enemies",
                        counter.current,
                        f64::from(counter.radius) / 10.0,
                        counter.enemies
                    ),
                    Some(Err(error)) => format!("unavailable · {error}"),
                    None => "unavailable · Skill is missing or ambiguous".into(),
                };
                observed.insert(format!("{} · Monster Power {reading}", condition.id));
            }
            if condition.field == Field::Darkness {
                let reading = match sample.poe2.darkness(sample.process, sample.session) {
                    Ok(counter) => format!("Darkness · {}/{}", counter.current, counter.maximum),
                    Err(error) => format!("Darkness · unavailable · {error}"),
                };
                observed.insert(reading);
            }
            if condition.field == Field::Rage || condition.field == Field::BuffStacks {
                let id = if condition.field == Field::Rage {
                    "rage"
                } else {
                    &condition.id
                };
                if let Some(value) = sample.read(condition) {
                    observed.insert(format!("{id} × {value}"));
                } else {
                    observed.insert(format!("{id} · unavailable"));
                }
            }
        }
        if !diagnostic_skills.is_empty() {
            for id in diagnostic_skills {
                if sample
                    .poe2_combo(id)
                    .is_some_and(|combo| combo.current.is_some())
                {
                    diagnostic_combos.insert(id);
                }
                match sample.poe2_command_cooldown(id) {
                    Some(Ok(Some(cooldown))) => {
                        let state = if cooldown.ready {
                            "Ready"
                        } else if cooldown.missing_targets > 0 {
                            "No eligible minion target"
                        } else if cooldown.blocked > 0 {
                            "Blocked by active minion effect"
                        } else {
                            "Recharging"
                        };
                        observed.insert(format!(
                            "{id} · Command readiness {state} · Linked entities {}",
                            cooldown.entities,
                        ));
                    }
                    Some(Err(error)) => {
                        observed.insert(format!("{id} · Cooldown unavailable ({error})"));
                    }
                    _ => {
                        if let Some(skills) = sample.poe2_skills() {
                            observed.insert(skills.reader_details(id));
                        }
                    }
                }
                if let Some(cost) = sample.poe2_ward_cost(id).filter(|&cost| cost > 0) {
                    let ward = sample.poe2_ward().map_or_else(
                        || "unavailable".into(),
                        |ward| format!("{}/{}", ward.current, ward.usable_max()),
                    );
                    observed.insert(format!("{id} · Runic Ward {ward} · {cost} required"));
                }
            }
        }
        for id in diagnostic_combos {
            let detail = match sample.poe2_requirements(id) {
                Some(Ok(requirements)) => match &requirements.combo {
                    Ok(combo) => {
                        let current = combo
                            .current
                            .map_or_else(|| "unavailable".into(), |n| n.to_string());
                        let requirement = match &combo.required {
                            Ok(Some(points)) => format!(" · {points} required"),
                            Err(error) => format!(" · requirement unavailable ({error})"),
                            Ok(None) => " · requirement unavailable".into(),
                        };
                        format!("{current}{requirement}")
                    }
                    Err(error) => error.clone(),
                },
                Some(Err(error)) => error.clone(),
                None => "unavailable".into(),
            };
            observed.insert(format!("{id} Combo · {detail}"));
        }
        if requested_buffs {
            let detail = sample.poe2_effect_sample().map_or_else(
                || "Player Buffs · Reader unavailable".into(),
                |effects| {
                    format!(
                        "Player Buffs · {} of {} entries identified",
                        effects.effects.len(),
                        effects.status_effect_count
                    )
                },
            );
            observed.insert(detail);
        }
        return (!observed.is_empty()).then(|| observed.into_iter().collect::<Vec<_>>().join("\n"));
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
    if sample.game == Game::Poe2 {
        sample.poe2_skills()?;
        return poe2::skills::deployment_catalog(
            sample.process,
            sample.session.poe2_probe().ok()?,
            sample.poe2.skills.as_ref()?.as_ref()?,
        )
        .ok();
    }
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
mod tests;
