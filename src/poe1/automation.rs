//! PoE1 policy: one demand-driven game snapshot, then independent
//! flask/skill candidates. Skill-specific rules never live in this scheduler.
use std::collections::BTreeMap;
use std::io;
use std::time::{Duration, Instant};

use crate::action::{dispatch, ActionRequest, Dispatch, DispatchError};
use crate::config::{Config, ConfigManager, ConfigReload};
use crate::engine::{GameAutomationPolicy, TickOutcome};
use crate::game::Game;
use crate::input::{is_process_foreground, KeyBinding};
use crate::process::Process;
use crate::recovery::{RecoveryDecision, RecoveryTimers};
use crate::rule_runtime::{RuleDispatch, RuleRuntime, RuleTick};
use crate::session::GameSession;

use super::activation::ActivationGuard;
use super::bindings::{BindingManager, BindingState};
use super::decision::{
    blocks_grace_period, choose_action_rotating_guarded, enabled_demand, needs_nearby_guarded,
};
use super::flasks::FlaskSnapshot;
use super::movement::{RunTracker, RUN_ANIMATION_ID};
use super::nearby::NearbySnapshot;
use super::rotation::FlaskRotation;
use super::skill_rules::{
    configured_rules, evaluate, nearby_conditions_met, observations_allow, preconditions_met,
    prioritize_guard_skills, requires_nearby, skill_attempt_ready, Condition, RuleDecision,
    SkillAttemptGuard, SkillRule,
};
use super::skills::SkillId;
use super::state::{Preflight, TickState};
use super::types::FlaskType;

pub fn run(
    process: &Process,
    session: GameSession,
    manager: &mut ConfigManager,
    control: &mut crate::runtime::BackendControl,
) -> io::Result<()> {
    let policy = Policy::new(manager.current())?;
    crate::engine::run(process, session, manager, policy, control)
}

struct Policy {
    bindings: BindingManager,
    activation_guard: ActivationGuard,
    recovery: RecoveryTimers,
    rotation: FlaskRotation,
    run_tracker: RunTracker,
    skill_rules: Vec<SkillRule>,
    skill_attempts: BTreeMap<SkillId, SkillAttemptGuard>,
    custom_rules: RuleRuntime,
    flask_read_warning: bool,
}

struct FlaskCandidate {
    slot: usize,
    flasks: FlaskSnapshot,
    proximity: Option<NearbySnapshot>,
    quicksilver_ready: bool,
    moving_ms: u64,
}

impl Policy {
    fn new(config: &Config) -> io::Result<Self> {
        let mut custom_rules = RuleRuntime::default();
        custom_rules.load(&config.custom_rules, false)?;
        Ok(Self {
            bindings: BindingManager::load()?,
            activation_guard: ActivationGuard::default(),
            recovery: RecoveryTimers::default(),
            rotation: FlaskRotation::default(),
            run_tracker: RunTracker::default(),
            skill_rules: configured_rules(&config.poe1.skills)?,
            skill_attempts: BTreeMap::new(),
            custom_rules,
            flask_read_warning: false,
        })
    }

    fn guard_ready(&self, skill: SkillId, now: Instant) -> bool {
        skill_attempt_ready(&self.skill_attempts, skill, now)
    }

    fn mark_skill(&mut self, skill: SkillId, sent_at: Instant) {
        self.skill_attempts
            .entry(skill)
            .or_default()
            .mark(skill, sent_at);
    }

    fn defer_skill(&mut self, skill: SkillId, started: Instant) {
        self.skill_attempts.entry(skill).or_default().defer(started);
    }

    fn record_flask(&mut self, slot: usize, kind: FlaskType, sent_at: Instant, critical: bool) {
        self.rotation.record(slot, kind);
        match kind {
            FlaskType::Life => self.recovery.sent(true, sent_at, critical),
            FlaskType::Mana => self.recovery.sent(false, sent_at, false),
            _ => {}
        }
    }

    fn flask_key(&self, slot: usize) -> io::Result<KeyBinding> {
        match self.bindings.current() {
            BindingState::Ready(keys) => Ok(keys[slot]),
            BindingState::Unavailable(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "PoE1 flask bindings changed during decision",
            )),
        }
    }
}

impl GameAutomationPolicy for Policy {
    fn banner(&self, config: &Config) {
        println!("Connected to Path of Exile 1.");
        println!("Settings:\n{}", config.poe1_summary());
        println!("{}", binding_label(self.bindings.current()));
        warn_key_conflicts(&self.skill_rules, self.bindings.current());
    }

    fn on_config_reload(&mut self, event: ConfigReload, config: &Config) {
        if !matches!(event, ConfigReload::Unchanged) {
            self.custom_rules.stop_channel();
            self.recovery.cancel_reactions();
        }
        match event {
            ConfigReload::Reloaded | ConfigReload::ProfileSwitched => {
                if let Err(error) = self.custom_rules.load(
                    &config.custom_rules,
                    matches!(event, ConfigReload::ProfileSwitched),
                ) {
                    self.custom_rules = RuleRuntime::default();
                    eprintln!("Custom rules unavailable: {error}");
                }
                // ConfigManager validated these presets before applying the reload.
                if let Ok(rules) = configured_rules(&config.poe1.skills) {
                    self.skill_rules = rules;
                }
                self.run_tracker.reset();
                self.rotation.reset();
                self.activation_guard.reset();
                self.recovery.reset();
                // Profile edits must not shorten Convocation's recast interval.
                self.skill_attempts
                    .retain(|skill, _| *skill == SkillId::Convocation);
                println!("PoE1 config reloaded:\n{}", config.poe1_summary());
                warn_key_conflicts(&self.skill_rules, self.bindings.current());
            }
            ConfigReload::Invalid(error) | ConfigReload::ReadError(error) => {
                eprintln!("PoE1 config read failed, keeping last valid config: {error}");
            }
            ConfigReload::Unchanged | ConfigReload::Removed => {}
        }
    }

    fn check_bindings(&mut self) {
        if self.bindings.reload() {
            self.custom_rules.stop_channel();
            self.recovery.cancel_reactions();
            println!("{}", binding_label(self.bindings.current()));
            warn_key_conflicts(&self.skill_rules, self.bindings.current());
        }
    }

    fn bindings_pause(&self, toggle: crate::input::AutomationKey) -> Option<&'static str> {
        if self.custom_rules.conflicts_with(toggle) {
            return Some("PAUSED (automation key conflicts with a custom rule)");
        }
        if self
            .skill_rules
            .iter()
            .any(|rule| toggle.conflicts_with(rule.key))
        {
            return Some("PAUSED (automation key conflicts with a skill)");
        }
        if let BindingState::Ready(keys) = self.bindings.current() {
            if keys.iter().any(|key| toggle.conflicts_with(*key)) {
                return Some("PAUSED (automation key conflicts with a flask)");
            }
        }
        if !self.skill_rules.is_empty() {
            return None;
        }
        match self.bindings.current() {
            BindingState::Ready(_) => None,
            BindingState::Unavailable(_) => Some("PAUSED (PoE1 keybindings unavailable)"),
        }
    }

    fn control_is_down(&self) -> bool {
        self.custom_rules.control_is_down()
    }

    fn observe_input(&mut self, pid: u32, armed: bool) {
        self.custom_rules.observe_input(pid, armed);
    }

    fn on_arm_change(&mut self, _armed: bool) {
        self.recovery.reset();
        self.run_tracker.reset();
        self.custom_rules.reset_conditions();
        self.activation_guard.reset();
        self.rotation.reset();
    }

    fn on_inactive(&mut self) {
        self.recovery.cancel_reactions();
        self.custom_rules.stop_channel();
        self.custom_rules.discard_input_edges();
        self.run_tracker.reset();
        self.custom_rules.reset_movement();
    }

    fn on_focus_lost(&mut self) {
        self.recovery.cancel_reactions();
        self.run_tracker.reset();
        self.custom_rules.reset_conditions();
    }

    fn after_refresh(&mut self) {
        self.recovery.cancel_reactions();
        self.activation_guard.reset();
        self.rotation.reset();
        self.run_tracker.reset();
        self.custom_rules.reset_conditions();
        self.flask_read_warning = false;
    }

    fn refresh(&mut self, _process: &Process, _session: &GameSession) -> io::Result<()> {
        Ok(())
    }

    fn recovery_thresholds(&self) -> [Option<f32>; 2] {
        self.recovery.thresholds()
    }

    fn focus_status(&self) -> &'static str {
        "PAUSED (PoE1 not focused)"
    }

    fn waiting_status(&self) -> &'static str {
        "WAITING FOR POE1 GAME STATE"
    }

    fn tick(
        &mut self,
        process: &Process,
        session: &mut GameSession,
        config: &Config,
        started: Instant,
    ) -> io::Result<TickOutcome> {
        let mut state = match TickState::sample(session, process, config.general.enable_in_hideout)
        {
            Ok(value) => value,
            Err(error) => return Ok(TickOutcome::RefreshFailed(error.to_string())),
        };
        if !state.area_allowed {
            self.recovery.cancel_reactions();
            self.run_tracker.reset();
            self.custom_rules.reset_conditions();
            return Ok(TickOutcome::Status("PAUSED (town or hideout)"));
        }
        if state.vitals.health.current <= 0 {
            self.recovery.cancel_reactions();
            self.run_tracker.reset();
            self.custom_rules.reset_conditions();
            return Ok(TickOutcome::Status("PAUSED (dead)"));
        }

        if self.custom_rules.holding() {
            self.recovery.cancel_reactions();
            if self.custom_rules.needs_movement() {
                self.custom_rules
                    .sample_movement(session.poe1_animation(process).ok(), started);
            }
            let area = session.poe1_area(process)?.clone();
            self.custom_rules
                .maintain_channel(crate::rule_runtime::channel::ChannelTick {
                    game: crate::game::Game::Poe1,
                    process,
                    session,
                    vitals: state.vitals,
                    area: &area,
                    bindings: None,
                    now: started,
                })?;
            return Ok(TickOutcome::Status("ENABLED (channelling)"));
        }

        let recovery = self.recovery.update(config, state.vitals, started);
        let flask_bindings_ready = matches!(self.bindings.current(), BindingState::Ready(_));
        if !flask_bindings_ready {
            self.recovery.cancel_reactions();
        }
        let flask_demand = flask_bindings_ready && enabled_demand(config, recovery);
        // Pending reactions must still pass the chat and grace-period checks.
        let recovery_waiting = flask_bindings_ready && recovery.reacting;
        let skill_demand = self.skill_rules.iter().any(|rule| {
            self.guard_ready(rule.id, started) && preconditions_met(rule, state.vitals)
        });
        if !flask_demand && !skill_demand && !recovery_waiting {
            self.run_tracker.reset();
            return self.custom_tick(process, session, started, state.vitals);
        }

        // Shared state readers run once per tick, regardless of which policy
        // requests a flask, a skill, or both.
        match state.chat(session, process) {
            Ok(true) => {
                self.recovery.cancel_reactions();
                self.custom_rules.reset_conditions();
                return Ok(TickOutcome::Status("PAUSED (chat or focus)"));
            }
            Ok(false) => {}
            Err(error) => return Ok(TickOutcome::RefreshFailed(error.to_string())),
        }
        let effects = match state.effects(session, process) {
            Ok(value) => value,
            Err(error) => return Ok(TickOutcome::RefreshFailed(error.to_string())),
        };
        if blocks_grace_period(effects) {
            self.recovery.cancel_reactions();
            self.custom_rules.reset_conditions();
            return Ok(TickOutcome::Status("ENABLED"));
        }

        let flask = if flask_demand {
            match self.select_flask(process, session, config, started, &mut state, recovery) {
                Ok(value) => {
                    if self.flask_read_warning {
                        println!("PoE1 flask reader recovered.");
                        self.flask_read_warning = false;
                    }
                    value
                }
                Err(error) => {
                    self.recovery.cancel_reactions();
                    // Interrupted player identity, memory I/O failures and all
                    // unclassified errors remain session-wide refresh events.
                    // Only a flask-local malformed inventory may be skipped,
                    // and only after a fresh player/vitals verification.
                    if !can_skip_flask_read_error(&error, skill_demand) {
                        return Ok(TickOutcome::RefreshFailed(error.to_string()));
                    }
                    if let Err(error) = session.poe1_verify_vitals(process) {
                        return Ok(TickOutcome::RefreshFailed(error.to_string()));
                    }
                    if !self.flask_read_warning {
                        eprintln!(
                            "PoE1 flask data unavailable ({error}); flask input suppressed, skill rules remain active."
                        );
                        self.flask_read_warning = true;
                    }
                    None
                }
            }
        } else {
            self.run_tracker.reset();
            None
        };

        // Only rules with passing cheap conditions enter the Actor request.
        // A single scan resolves readiness for *all* requested skills.
        let mut candidates = Vec::new();
        let observed_effects = state.effects(session, process)?.clone();
        for rule in &self.skill_rules {
            if !self.guard_ready(rule.id, started)
                || !observations_allow(rule, state.vitals, &observed_effects)
            {
                continue;
            }
            if let BindingState::Ready(flask_keys) = self.bindings.current() {
                if flask_keys.contains(&rule.key) {
                    continue;
                }
            }
            // A proximity-gated skill fails closed when the census is
            // unavailable. TickState reuses a flask's existing census.
            if requires_nearby(rule) {
                let nearby = state.nearby(session, process).ok();
                if !nearby_conditions_met(rule, nearby) {
                    continue;
                }
            }
            candidates.push(rule.clone());
        }
        let requested: Vec<SkillId> = candidates
            .iter()
            .filter(|rule| requires_skill_readiness(rule))
            .map(|rule| rule.id)
            .collect();
        let statuses = if requested.is_empty() {
            None
        } else {
            match state.skills(session, process, &requested) {
                Ok(value) => Some(value.clone()),
                Err(error) => {
                    // All affected skill rules fail closed; flask candidates
                    // remain valid and do not get delayed by this failure.
                    eprintln!("PoE1 skill snapshot unavailable: {error}");
                    for id in &requested {
                        self.defer_skill(*id, started);
                    }
                    None
                }
            }
        };
        let mut skills = Vec::new();
        for rule in candidates {
            let readiness = statuses.as_ref().and_then(|all| all.get(&rule.id)).copied();
            if evaluate(
                &rule,
                state.vitals,
                &observed_effects,
                state.observed_nearby(),
                readiness,
            ) == RuleDecision::Eligible
            {
                skills.push(rule);
            }
        }

        if flask.is_none() && skills.is_empty() {
            return self.custom_tick(process, session, started, state.vitals);
        }

        // A single fresh state check protects *both* candidates. Each
        // dispatched key still performs its own immediate focus checks.
        let mut preflight = match Preflight::sample(session, process) {
            Ok(value) => value,
            Err(error) => return Ok(TickOutcome::RefreshFailed(error.to_string())),
        };
        if preflight.chat || preflight.vitals.health.current <= 0 {
            self.recovery.cancel_reactions();
            self.custom_rules.reset_conditions();
            return Ok(TickOutcome::Status("PAUSED (chat or focus)"));
        }
        if blocks_grace_period(&preflight.effects) {
            self.recovery.cancel_reactions();
            self.custom_rules.reset_conditions();
            return Ok(TickOutcome::Status("ENABLED"));
        }
        // Keep tracking on ticks where built-in actions take priority.
        if self.custom_rules.needs_movement() {
            self.custom_rules
                .sample_movement(state.animation(session, process).ok(), started);
        }

        if let Some(candidate) = flask {
            let outcome =
                self.send_flask(process, session, config, started, &preflight, candidate)?;
            if outcome != TickOutcome::Status("ENABLED") {
                // Focus loss and stale shared state legitimately halt the tick.
                return Ok(outcome);
            }
        } else if flask_bindings_ready && (!flask_demand || !self.flask_read_warning) {
            self.recovery.update(config, preflight.vitals, started);
        }
        let requested: Vec<SkillId> = skills
            .iter()
            .filter(|rule| requires_skill_readiness(rule))
            .map(|rule| rule.id)
            .collect();
        let fresh_statuses = if requested.is_empty() {
            None
        } else {
            match preflight.skills(session, process, &requested) {
                Ok(value) => Some(value.clone()),
                Err(error) => {
                    eprintln!("PoE1 skill preflight unavailable: {error}");
                    for id in &requested {
                        self.defer_skill(*id, started);
                    }
                    None
                }
            }
        };
        prioritize_guard_skills(&mut skills, preflight.vitals);
        for rule in skills {
            if !self.guard_ready(rule.id, started) {
                continue;
            }
            let readiness = fresh_statuses
                .as_ref()
                .and_then(|all| all.get(&rule.id))
                .copied();
            if evaluate(
                &rule,
                preflight.vitals,
                &preflight.effects,
                state.observed_nearby(),
                readiness,
            ) != RuleDecision::Eligible
            {
                continue;
            }
            if rule.id == SkillId::BoneOffering {
                match session.poe1_minion_bone_offering(process) {
                    Ok(false) => {}
                    Ok(true) => {
                        self.defer_skill(rule.id, started);
                        continue;
                    }
                    Err(error) => {
                        if let Err(error) = session.poe1_verify_vitals(process) {
                            return Ok(TickOutcome::RefreshFailed(error.to_string()));
                        }
                        self.defer_skill(rule.id, started);
                        eprintln!("PoE1 Bone Offering minion state unavailable: {error}");
                        continue;
                    }
                }
            }
            match dispatch(process, ActionRequest::skill(rule.key), || {
                if rule.id == SkillId::BoneOffering && session.poe1_chat_active(process)? {
                    return Ok(None);
                }
                Ok(Some(()))
            }) {
                Ok(Dispatch::Sent { sent_at, .. }) => {
                    self.mark_skill(rule.id, sent_at);
                    println!("{} -> {}", rule.id.label(), rule.key.label());
                }
                Ok(Dispatch::Skipped) if !is_process_foreground(process.pid()) => {
                    self.recovery.cancel_reactions();
                    return Ok(TickOutcome::Status("PAUSED (chat or focus)"));
                }
                Ok(Dispatch::Skipped) => {}
                Err(DispatchError::Validation(error)) => {
                    return Ok(TickOutcome::RefreshFailed(error.to_string()));
                }
                Err(DispatchError::Input(error)) => {
                    self.defer_skill(rule.id, started);
                    eprintln!("PoE1 {} input failed: {error}", rule.id.label());
                }
            }
        }
        Ok(TickOutcome::Status("ENABLED"))
    }
}

impl Policy {
    fn custom_tick(
        &mut self,
        process: &Process,
        session: &mut GameSession,
        started: Instant,
        vitals: crate::game_state::LiveVitals,
    ) -> io::Result<TickOutcome> {
        if !self.custom_rules.active() {
            return Ok(TickOutcome::Status("ENABLED"));
        }
        let BindingState::Ready(flask_keys) = self.bindings.current() else {
            self.recovery.cancel_reactions();
            return Ok(TickOutcome::Status(
                "PAUSED (custom rule bindings unavailable)",
            ));
        };
        match session.poe1_chat_active(process) {
            Ok(true) => {
                self.recovery.cancel_reactions();
                self.custom_rules.reset_conditions();
                return Ok(TickOutcome::Status("PAUSED (chat or focus)"));
            }
            Ok(false) => {}
            Err(error) => return Ok(TickOutcome::RefreshFailed(error.to_string())),
        }
        let area = match session.poe1_area(process) {
            Ok(area) => area.clone(),
            Err(error) => return Ok(TickOutcome::RefreshFailed(error.to_string())),
        };
        if self.custom_rules.needs_movement() {
            self.custom_rules
                .sample_movement(session.poe1_animation(process).ok(), started);
        }
        let reserved: Vec<_> = flask_keys
            .iter()
            .copied()
            .chain(self.skill_rules.iter().map(|rule| rule.key))
            .collect();
        let attempts = &self.skill_attempts;
        match self.custom_rules.tick(
            RuleTick {
                game: Game::Poe1,
                process,
                session,
                vitals,
                area: &area,
                reserved: &reserved,
                flask_keys,
                flask_guard: &mut self.activation_guard,
                now: started,
            },
            |name| {
                SkillId::from_internal_name(name)
                    .is_none_or(|id| skill_attempt_ready(attempts, id, started))
            },
        ) {
            Ok(Some(RuleDispatch::Skill { name, sent_at })) => {
                if let Some(skill) = SkillId::from_internal_name(&name) {
                    self.mark_skill(skill, sent_at);
                }
            }
            Ok(Some(RuleDispatch::Flask {
                slot,
                kind,
                sent_at,
                vitals,
            })) => {
                self.record_flask(slot, kind, sent_at, self.recovery.is_critical(vitals));
            }
            Ok(None | Some(RuleDispatch::Input)) => {}
            Err(DispatchError::Validation(error)) => {
                return Ok(TickOutcome::RefreshFailed(error.to_string()))
            }
            Err(DispatchError::Input(error)) => eprintln!("Custom rule input failed: {error}"),
        }
        if self.custom_rules.holding() {
            self.recovery.cancel_reactions();
        }
        Ok(TickOutcome::Status("ENABLED"))
    }

    fn select_flask(
        &mut self,
        process: &Process,
        session: &mut GameSession,
        config: &Config,
        started: Instant,
        state: &mut TickState,
        recovery: RecoveryDecision,
    ) -> io::Result<Option<FlaskCandidate>> {
        // Only Quicksilver needs animation; do not read it for other flasks.
        let moving_ms = config.poe1.quicksilver_min_run_ms;
        let quicksilver_ready = if moving_ms > 0 && config.poe1.utility.quicksilver {
            let animation = state.animation(session, process).ok();
            self.run_tracker
                .observe(animation, started, Duration::from_millis(moving_ms))
        } else {
            self.run_tracker.reset();
            true
        };
        let flasks = state.flasks(session, process)?.clone();
        let mut effects = state.effects(session, process)?.clone();
        self.activation_guard
            .apply_to(started, state.vitals, &flasks, &mut effects);
        let proximity = if needs_nearby_guarded(
            config,
            state.vitals,
            &flasks,
            &effects,
            quicksilver_ready,
            !self.activation_guard.life_input_pending(),
            recovery,
        ) {
            state.nearby(session, process).ok().cloned()
        } else {
            None
        };
        let chosen = choose_action_rotating_guarded(
            config,
            state.vitals,
            &flasks,
            &effects,
            quicksilver_ready,
            proximity.as_ref(),
            &self.rotation,
            !self.activation_guard.life_input_pending(),
            recovery,
        );
        Ok(chosen.map(|slot| FlaskCandidate {
            slot,
            flasks,
            proximity,
            quicksilver_ready,
            moving_ms,
        }))
    }

    fn send_flask(
        &mut self,
        process: &Process,
        session: &mut GameSession,
        config: &Config,
        started: Instant,
        preflight: &Preflight,
        candidate: FlaskCandidate,
    ) -> io::Result<TickOutcome> {
        let slot = candidate.slot;
        let key = self.flask_key(slot)?;
        let quicksilver_motion_ok = if candidate.moving_ms > 0
            && candidate.flasks.slots[slot]
                .as_ref()
                .is_some_and(|flask| flask.flask_type == FlaskType::Quicksilver)
        {
            candidate.quicksilver_ready
                && session.poe1_verify_animation(process).ok() == Some(RUN_ANIMATION_ID)
        } else {
            true
        };
        if !quicksilver_motion_ok {
            self.run_tracker.reset();
        }
        let mut effects = preflight.effects.clone();
        self.activation_guard
            .apply_to(started, preflight.vitals, &candidate.flasks, &mut effects);
        let recovery = self.recovery.update(config, preflight.vitals, started);
        let still_selected = choose_action_rotating_guarded(
            config,
            preflight.vitals,
            &candidate.flasks,
            &effects,
            candidate.quicksilver_ready,
            candidate.proximity.as_ref(),
            &self.rotation,
            !self.activation_guard.life_input_pending(),
            recovery,
        ) == Some(slot);
        if !quicksilver_motion_ok || !still_selected {
            return Ok(TickOutcome::Status("ENABLED"));
        }

        match dispatch(process, ActionRequest::flask(slot, key), || {
            Ok(Some(preflight.vitals))
        }) {
            Ok(Dispatch::Sent { validated, sent_at }) => {
                if let Some(flask) = &candidate.flasks.slots[slot] {
                    self.activation_guard.mark(
                        slot,
                        flask.flask_type,
                        sent_at,
                        validated,
                        &candidate.flasks,
                    );
                    if flask.unique.is_some() {
                        self.activation_guard.mark_unique(slot, &candidate.flasks);
                    }
                    self.record_flask(slot, flask.flask_type, sent_at, recovery.critical);
                    println!(
                        "{} flask (slot {}) -> {} | charges {} | effective cost {}",
                        flask
                            .unique
                            .map_or(flask.flask_type.name(), |kind| kind.name()),
                        slot + 1,
                        key.label(),
                        flask.current_charges,
                        flask.effective_per_use.unwrap_or_default()
                    );
                }
            }
            Ok(Dispatch::Skipped) if !is_process_foreground(process.pid()) => {
                self.recovery.cancel_reactions();
                return Ok(TickOutcome::Status("PAUSED (chat or focus)"));
            }
            Ok(Dispatch::Skipped) => {}
            Err(DispatchError::Validation(error)) => {
                return Ok(TickOutcome::RefreshFailed(error.to_string()));
            }
            Err(DispatchError::Input(error)) => return Err(error),
        }
        Ok(TickOutcome::Status("ENABLED"))
    }
}

/// Only malformed flask-inventory observations may be isolated from an
/// otherwise healthy player/session. A fresh identity check is required at
/// the call site; I/O failures and identity transitions trigger Refresh.
fn can_skip_flask_read_error(error: &io::Error, skill_demand: bool) -> bool {
    skill_demand && error.kind() == io::ErrorKind::InvalidData
}

/// Report conflicting keys only when configuration/bindings actually change,
/// never every 100 ms. Conflicting skills are already denied at selection.
fn conflicting_skill_bindings(
    rules: &[SkillRule],
    bindings: &BindingState,
) -> Vec<(SkillId, usize, KeyBinding)> {
    let BindingState::Ready(keys) = bindings else {
        return Vec::new();
    };
    rules
        .iter()
        .flat_map(|rule| {
            keys.iter().enumerate().filter_map(move |(slot, binding)| {
                (*binding == rule.key).then_some((rule.id, slot + 1, rule.key))
            })
        })
        .collect()
}

fn warn_key_conflicts(rules: &[SkillRule], bindings: &BindingState) {
    for (skill, slot, key) in conflicting_skill_bindings(rules, bindings) {
        eprintln!(
            "PoE1 key conflict: {} uses {} (flask slot {slot}); suppressing skill input until the bindings change.",
            skill.label(),
            key.label()
        );
    }
}

fn requires_skill_readiness(rule: &SkillRule) -> bool {
    rule.conditions
        .iter()
        .any(|condition| matches!(condition, Condition::SkillUsable))
}

fn binding_label(state: &BindingState) -> String {
    match state {
        BindingState::Ready(keys) => format!(
            "PoE1 flask keys: {}",
            keys.iter()
                .enumerate()
                .map(|(i, k)| format!("{}={}", i + 1, k.label()))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        BindingState::Unavailable(error) => format!("PoE1 bindings unavailable: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::input::KeyModifier;

    use super::*;

    #[test]
    fn local_flask_error_is_skippable_only_when_skill_policy_needs_it() {
        let inventory = io::Error::new(io::ErrorKind::InvalidData, "malformed flask inventory");
        let player_changed = io::Error::new(io::ErrorKind::Interrupted, "player changed");
        let io_error = io::Error::other("unreadable process memory");
        assert!(can_skip_flask_read_error(&inventory, true));
        assert!(!can_skip_flask_read_error(&inventory, false));
        assert!(!can_skip_flask_read_error(&player_changed, true));
        assert!(!can_skip_flask_read_error(&io_error, true));
    }

    #[test]
    fn detects_skill_to_flask_conflicts_without_blocking_unrelated_skills() {
        let config = Config::default();
        let mut settings = config.poe1.skills.clone();
        settings.molten_shell.enabled = true;
        settings.molten_shell.key = "R".into();
        settings.blood_rage.enabled = true;
        settings.blood_rage.key = "T".into();
        let rules = configured_rules(&settings).unwrap();
        let mut keys = [KeyBinding::new(b'1' as u16, KeyModifier::None); 5];
        keys[2] = KeyBinding::new(b'R' as u16, KeyModifier::None);
        let warnings = conflicting_skill_bindings(&rules, &BindingState::Ready(keys));
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].0, SkillId::MoltenShell);
        assert_eq!(warnings[0].1, 3);
        assert!(
            conflicting_skill_bindings(&rules, &BindingState::Unavailable("unknown".into()))
                .is_empty()
        );
    }
}
