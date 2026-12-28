//! PoE2 flask policy. Presets and custom rules share per-slot recovery feedback.
use std::io;
use std::time::{Duration, Instant};

use crate::action::{dispatch, ActionRequest, Dispatch, DispatchError};
use crate::area::AreaInfo;
use crate::config::{Config, ConfigManager, ConfigReload};
use crate::engine::{GameAutomationPolicy, TickOutcome};
use crate::game_state::{LiveVitals, VitalPool};
use crate::input::KeyBinding;
use crate::process::Process;
use crate::recovery::{RecoveryAttempt, RecoveryDecision, RecoveryTimers};
use crate::rule_runtime::{Poe2RuleTick, RuleRuntime};
use crate::session::GameSession;

use super::area::resolve_area_info;
use super::bindings::{BindingManager, BindingReload, GameBindings};
use super::buffs::{
    resolve_flask_lock_probe, sample_flask_locks, sample_flask_locks_with_catalog, BuffCatalog,
    FlaskLockProbe, FlaskLocks,
};
use super::flasks::{
    resolve_flask_inventory_probe, sample_flask_charges_fast, FlaskChargeCache,
    FlaskChargeSnapshot, FlaskChargeState, FlaskInventoryProbe,
};

const LIFE_FLASK_SLOT: usize = 0;
const MANA_FLASK_SLOT: usize = 1;
// An input error can mean a partially delivered key sequence. Keep the old
// retry backoff for that case without waiting forever for a game response.
const INPUT_ERROR_BACKOFF: Duration = Duration::from_secs(1);
const BAD_SAMPLE_LIMIT: u32 = 3;

struct RuntimeState {
    area: AreaInfo,
    flask_probe: FlaskLockProbe,
    charge_probe: FlaskInventoryProbe,
    charge_cache: FlaskChargeCache,
}

impl RuntimeState {
    fn resolve(process: &Process, session: &GameSession) -> io::Result<Self> {
        let vitals = session.poe2_probe()?;
        let area = resolve_area_info(process, vitals)?;
        let flask_probe = resolve_flask_lock_probe(process, vitals)?;
        let charge_probe = resolve_flask_inventory_probe(process, vitals)?;
        Ok(Self {
            area,
            flask_probe,
            charge_probe,
            charge_cache: FlaskChargeCache::default(),
        })
    }

    fn area_instance_is_current(
        &self,
        process: &Process,
        session: &GameSession,
    ) -> io::Result<bool> {
        let vitals = session.poe2_probe()?;
        let current =
            process.read_u64(vitals.in_game_state + vitals.area_instance_offset)? as usize;
        Ok(current == vitals.area_instance)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct FlaskReading {
    charges: FlaskChargeState,
    pool: VitalPool,
}

impl FlaskReading {
    fn from_slot(slot: usize, vitals: LiveVitals, charges: FlaskChargeSnapshot) -> Option<Self> {
        let pool = match slot {
            LIFE_FLASK_SLOT => vitals.health,
            MANA_FLASK_SLOT => vitals.mana?,
            _ => return None,
        };
        Some(Self {
            charges: charges.slots[slot]?,
            pool,
        })
    }

    fn item(self) -> (usize, usize) {
        (self.charges.inventory_item, self.charges.item_entity)
    }
}

enum FlaskGuard {
    Pending {
        item: (usize, usize),
        attempt: RecoveryAttempt,
    },
    InputError(Instant),
}

#[derive(Default)]
struct FlaskState {
    guard: Option<FlaskGuard>,
    charge_block_reported: bool,
}

impl FlaskState {
    // Observe every valid tick, even above threshold, during an effect, or
    // with the preset off. Rule actions share this state with the preset.
    fn observe(&mut self, slot: usize, now: Instant, sample: FlaskSample) {
        let settled = match &mut self.guard {
            None => return,
            Some(FlaskGuard::InputError(at)) => {
                now.saturating_duration_since(*at) >= INPUT_ERROR_BACKOFF
            }
            Some(FlaskGuard::Pending { item, attempt }) => {
                // The tick starts before dispatch. Don't consume a loss on an
                // early poll that cannot yet allow the next input.
                if !attempt.minimum_elapsed(now) {
                    return;
                }
                let Some(reading) = FlaskReading::from_slot(slot, sample.vitals, sample.charges)
                else {
                    return;
                };
                // Never compare charges across an equipment change.
                reading.item() != *item
                    || attempt.settled(
                        now,
                        Some(reading.charges.current),
                        Some(reading.pool.current),
                    )
            }
        };
        if settled {
            self.guard = None;
        }
    }

    fn ready(&self) -> bool {
        self.guard.is_none()
    }

    fn mark_fired(&mut self, sent_at: Instant, reading: FlaskReading) {
        self.guard = Some(FlaskGuard::Pending {
            item: reading.item(),
            attempt: RecoveryAttempt::new(sent_at, reading.charges.current, reading.pool.current),
        });
        self.charge_block_reported = false;
    }

    fn clear_block_notice(&mut self) {
        self.charge_block_reported = false;
    }
}

pub(crate) struct RuleFlasks<'a> {
    recovery: &'a mut RecoveryTimers,
    states: [&'a mut FlaskState; super::FLASK_SLOT_COUNT],
    locks: FlaskLocks,
    charges: FlaskChargeSnapshot,
    lock_probe: &'a mut FlaskLockProbe,
    charge_probe: &'a FlaskInventoryProbe,
    charge_cache: &'a mut FlaskChargeCache,
}

impl RuleFlasks<'_> {
    pub(crate) fn ready(&self, slot: usize, vitals: LiveVitals) -> bool {
        self.states.get(slot).is_some_and(|state| state.ready())
            && rule_flask_blocker(slot, vitals, self.locks, self.charges).is_none()
    }

    pub(crate) fn verify(
        &mut self,
        process: &Process,
        probe: &super::Probe,
        slot: usize,
        vitals: LiveVitals,
    ) -> io::Result<Option<FlaskReading>> {
        if !self.ready(slot, vitals) {
            return Ok(None);
        }
        super::reader::with_player(process, probe, || {
            let locks = sample_flask_locks(process, self.lock_probe)?;
            let charges = sample_flask_charges_fast(process, self.charge_probe, self.charge_cache)?;
            Ok(verified_reading(
                slot,
                vitals,
                locks,
                charges,
                self.charges.slots[slot],
            ))
        })
    }

    pub(crate) fn mark_fired(&mut self, slot: usize, sent_at: Instant, reading: FlaskReading) {
        self.states[slot].mark_fired(sent_at, reading);
        let life = slot == LIFE_FLASK_SLOT;
        self.recovery.sent(
            life,
            sent_at,
            life && self.recovery.critical_at(reading.pool.percentage()),
        );
    }

    pub(crate) fn mark_input_error(&mut self, slot: usize) {
        self.states[slot].guard = Some(FlaskGuard::InputError(Instant::now()));
    }
}

fn verified_reading(
    slot: usize,
    vitals: LiveVitals,
    locks: FlaskLocks,
    charges: FlaskChargeSnapshot,
    expected: Option<FlaskChargeState>,
) -> Option<FlaskReading> {
    if rule_flask_blocker(slot, vitals, locks, charges).is_some() {
        return None;
    }
    let expected = expected?;
    let reading = FlaskReading::from_slot(slot, vitals, charges)?;
    (reading.item() == (expected.inventory_item, expected.item_entity)).then_some(reading)
}

pub(crate) fn rule_flask_blocker(
    slot: usize,
    vitals: LiveVitals,
    locks: FlaskLocks,
    charges: FlaskChargeSnapshot,
) -> Option<&'static str> {
    let Some(flask) = charges.slots.get(slot).copied().flatten() else {
        return Some("No usable flask in this slot");
    };
    match slot {
        LIFE_FLASK_SLOT if ci_like_defense(vitals.health, vitals.energy_shield) => {
            return Some("Life flask unavailable with 1 maximum Life");
        }
        MANA_FLASK_SLOT if vitals.mana.and_then(VitalPool::percentage).is_none() => {
            return Some("Mana pool unavailable");
        }
        _ => {}
    }
    if locks.slots[slot] {
        return Some("Flask effect already active");
    }
    if !flask.usable() {
        return Some("Not enough charges");
    }
    None
}

struct Policy {
    bindings: BindingManager,
    custom_rules: RuleRuntime,
    runtime: RuntimeState,
    recovery: RecoveryTimers,
    health_state: FlaskState,
    mana_state: FlaskState,
    bad_samples: u32,
    buff_catalog: Option<BuffCatalog>,
    next_catalog_sample: Instant,
}

impl Policy {
    fn new(
        process: &Process,
        session: &GameSession,
        config: &Config,
        capture_buffs: bool,
    ) -> io::Result<Self> {
        let mut custom_rules = RuleRuntime::default();
        custom_rules.load(&config.custom_rules, false)?;
        Ok(Self {
            bindings: BindingManager::load()?,
            custom_rules,
            runtime: RuntimeState::resolve(process, session)?,
            recovery: RecoveryTimers::default(),
            health_state: FlaskState::default(),
            mana_state: FlaskState::default(),
            bad_samples: 0,
            buff_catalog: capture_buffs.then(BuffCatalog::default),
            next_catalog_sample: Instant::now(),
        })
    }

    fn reset_flasks(&mut self) {
        self.recovery.cancel_reactions();
        self.health_state = FlaskState::default();
        self.mana_state = FlaskState::default();
    }

    fn bad_sample(&mut self, error: io::Error) -> TickOutcome {
        self.recovery.cancel_reactions();
        self.custom_rules.stop_channel();
        self.bad_samples = self.bad_samples.saturating_add(1);
        if error.kind() == io::ErrorKind::Interrupted || self.bad_samples >= BAD_SAMPLE_LIMIT {
            TickOutcome::RefreshFailed(error.to_string())
        } else {
            // Preserve PoE2's historical tolerance of transient read errors.
            TickOutcome::ReadFailed(error.to_string())
        }
    }
}

pub fn run(
    process: &Process,
    session: GameSession,
    config_manager: &mut ConfigManager,
    control: &mut crate::runtime::BackendControl,
) -> io::Result<()> {
    let policy = Policy::new(
        process,
        &session,
        config_manager.current(),
        control.is_supervised(),
    )?;
    crate::engine::run(process, session, config_manager, policy, control)
}

impl GameAutomationPolicy for Policy {
    fn banner(&self, config: &Config) {
        println!("Connected to Path of Exile 2.");
        println!("{}", config.poe2_summary());
        println!("{}", self.bindings.current().summary());
    }

    fn on_config_reload(&mut self, event: ConfigReload, config: &Config) {
        if !matches!(event, ConfigReload::Unchanged) {
            self.recovery.cancel_reactions();
            self.custom_rules.stop_channel();
        }
        match event {
            ConfigReload::Unchanged => {}
            ConfigReload::Reloaded | ConfigReload::ProfileSwitched => {
                self.recovery.reset();
                self.reset_flasks();
                println!("Config reloaded: {}", config.poe2_summary());
                if let Err(error) = self.custom_rules.load(
                    &config.custom_rules,
                    matches!(event, ConfigReload::ProfileSwitched),
                ) {
                    self.custom_rules = RuleRuntime::default();
                    eprintln!("Custom rules unavailable: {error}");
                }
            }
            ConfigReload::Removed => {
                println!("Config: config.toml removed; keeping previous settings.");
            }
            ConfigReload::Invalid(error) => {
                println!("Config reload failed: {error}");
                println!("Keeping previous settings.");
            }
            ConfigReload::ReadError(error) => {
                println!("Config reload read failed: {error}");
                println!("Keeping previous settings.");
            }
        }
    }

    fn check_bindings(&mut self) {
        match self.bindings.check_for_reload() {
            BindingReload::Unchanged => {}
            BindingReload::Reloaded => {
                self.recovery.cancel_reactions();
                self.custom_rules.stop_channel();
                println!("Bindings reloaded: {}", self.bindings.current().summary());
            }
            BindingReload::Removed => {
                println!("PoE2 input config removed; auto input paused until it returns.");
            }
            BindingReload::Invalid(error) => {
                println!("PoE2 binding reload failed: {error}");
                println!("Auto input paused until valid bindings can be read.");
            }
            BindingReload::ReadError(error) => {
                println!("PoE2 binding check failed: {error}");
                println!("Auto input paused until bindings can be read again.");
            }
        }
    }

    fn bindings_pause(&self, toggle: crate::input::AutomationKey) -> Option<&'static str> {
        if self.custom_rules.conflicts_with(toggle) {
            return Some("PAUSED (automation key conflicts with a custom rule)");
        }
        match self.bindings.current() {
            GameBindings::Keyboard { life, mana, .. }
                if toggle.conflicts_with(*life) || toggle.conflicts_with(*mana) =>
            {
                Some("PAUSED (automation key conflicts with a flask)")
            }
            GameBindings::Keyboard { .. } => None,
            GameBindings::Gamepad => Some("PAUSED (gamepad input not supported yet)"),
            GameBindings::UnsupportedMode(_) => Some("PAUSED (unsupported PoE2 input mode)"),
            GameBindings::Unavailable(_) => Some("PAUSED (PoE2 input bindings unavailable)"),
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
        self.reset_flasks();
        self.bad_samples = 0;
        self.custom_rules.reset_conditions();
    }

    fn on_inactive(&mut self) {
        self.recovery.cancel_reactions();
        self.custom_rules.stop_channel();
        self.custom_rules.discard_input_edges();
        self.custom_rules.reset_movement();
    }
    fn on_focus_lost(&mut self) {
        self.recovery.cancel_reactions();
        self.custom_rules.reset_conditions();
    }

    fn after_refresh(&mut self) {
        self.recovery.cancel_reactions();
        self.bad_samples = 0;
        self.custom_rules.reset_conditions();
    }

    fn refresh(&mut self, process: &Process, session: &GameSession) -> io::Result<()> {
        // A focus change also refreshes probes. Preserve pending feedback
        // for the same player and area instead of treating focus as a send.
        let fresh = RuntimeState::resolve(process, session)?;
        if self.runtime.charge_probe.area_instance != fresh.charge_probe.area_instance
            || self.runtime.flask_probe.local_player != fresh.flask_probe.local_player
            || self.runtime.flask_probe.player_id != fresh.flask_probe.player_id
        {
            self.reset_flasks();
        }
        self.runtime = fresh;
        Ok(())
    }

    fn recovery_thresholds(&self) -> [Option<f32>; 2] {
        self.recovery.thresholds()
    }

    fn focus_status(&self) -> &'static str {
        "PAUSED (PoE2 not focused)"
    }

    fn waiting_status(&self) -> &'static str {
        "WAITING FOR GAME STATE"
    }

    fn tick(
        &mut self,
        process: &Process,
        session: &mut GameSession,
        config: &Config,
        started: Instant,
    ) -> io::Result<TickOutcome> {
        // Keep PoE2's fast forbidden-area path: don't sample vitals in town.
        if !self
            .runtime
            .area
            .allows_auto_flask(config.general.enable_in_hideout)
        {
            self.custom_rules.reset_conditions();
            self.recovery.cancel_reactions();
            let status = area_status(&self.runtime.area, config);
            return Ok(
                match self.runtime.area_instance_is_current(process, session) {
                    Ok(true) => TickOutcome::Status(status),
                    Ok(false) => TickOutcome::RefreshFailed("PoE2 AreaInstance changed".to_owned()),
                    Err(error) => TickOutcome::RefreshFailed(error.to_string()),
                },
            );
        }

        let vitals = match session.vitals(process) {
            Ok(vitals) => {
                self.bad_samples = 0;
                vitals
            }
            Err(error) => return Ok(self.bad_sample(error)),
        };

        if player_is_dead(vitals.health) {
            self.custom_rules.reset_conditions();
            self.reset_flasks();
            return Ok(TickOutcome::Status("PAUSED (dead)"));
        }

        let decision = self.recovery.update(config, vitals, started);
        if decision.reacting {
            // A pending delay must not mature while the player is protected.
            match super::buffs::player_effects(process, session.poe2_probe()?) {
                Ok(effects) if effects.grace_period() == Some(false) => {}
                Ok(_) => {
                    self.recovery.cancel_reactions();
                    self.custom_rules.reset_conditions();
                    return Ok(TickOutcome::Status("PAUSED (grace period)"));
                }
                Err(error) => return Ok(self.bad_sample(error)),
            }
        }
        if self.custom_rules.active() || decision.reacting {
            match super::hotbar::chat_active(process, session.poe2_probe()?) {
                Ok(false) => {}
                Ok(true) => {
                    self.custom_rules.reset_conditions();
                    self.recovery.cancel_reactions();
                    return Ok(TickOutcome::Status("PAUSED (chat)"));
                }
                Err(error) => {
                    self.custom_rules.reset_conditions();
                    self.recovery.cancel_reactions();
                    return Ok(TickOutcome::ReadFailed(format!("PoE2 chat state: {error}")));
                }
            }
            if self.custom_rules.needs_movement() {
                self.custom_rules.sample_movement_state(
                    super::movement::read(process, session.poe2_probe()?).ok(),
                    started,
                );
            }
        }

        if self
            .custom_rules
            .maintain_channel(crate::rule_runtime::channel::ChannelTick {
                game: crate::game::Game::Poe2,
                process,
                session,
                vitals,
                area: &self.runtime.area,
                bindings: Some(&self.bindings),
                now: started,
            })?
        {
            self.recovery.cancel_reactions();
            return Ok(TickOutcome::Status("ENABLED (channelling)"));
        }

        let catalog = self
            .buff_catalog
            .as_mut()
            .filter(|_| started >= self.next_catalog_sample);
        let locks = if let Some(catalog) = catalog {
            self.next_catalog_sample = started + Duration::from_millis(500);
            let result = sample_flask_locks_with_catalog(
                process,
                &mut self.runtime.flask_probe,
                Some(catalog),
            );
            session.observe_poe2_buffs(catalog.take_new());
            result
        } else {
            sample_flask_locks_with_catalog(process, &mut self.runtime.flask_probe, None)
        };
        let action_state = locks.and_then(|locks| {
            let charges = sample_flask_charges_fast(
                process,
                &self.runtime.charge_probe,
                &mut self.runtime.charge_cache,
            )?;
            Ok((locks, charges))
        });

        match action_state {
            Ok((locks, charges)) => {
                self.bad_samples = 0;
                let probe = session.poe2_probe()?;
                let mut sample_fresh = || {
                    if !self.bindings.is_current() {
                        return Ok(None);
                    }
                    super::reader::with_player(process, probe, || {
                        let effects = super::buffs::player_effects(process, probe)?;
                        if effects.grace_period() != Some(false)
                            || super::hotbar::chat_active(process, probe)?
                        {
                            return Ok(None);
                        }
                        let locks = sample_flask_locks(process, &mut self.runtime.flask_probe)?;
                        let charges = sample_flask_charges_fast(
                            process,
                            &self.runtime.charge_probe,
                            &mut self.runtime.charge_cache,
                        )?;
                        let vitals = super::sample_vitals(process, probe)?;
                        Ok(Some(FlaskSample {
                            vitals,
                            locks,
                            charges,
                        }))
                    })
                };
                let (life_binding, mana_binding) = match self.bindings.current() {
                    GameBindings::Keyboard { life, mana, .. } => (*life, *mana),
                    _ => {
                        return Ok(TickOutcome::Status(
                            "PAUSED (PoE2 input bindings unavailable)",
                        ))
                    }
                };

                let sample = FlaskSample {
                    vitals,
                    locks,
                    charges,
                };
                self.health_state.observe(LIFE_FLASK_SLOT, started, sample);
                self.mana_state.observe(MANA_FLASK_SLOT, started, sample);
                let mut tick = PresetTick {
                    config,
                    decision,
                    started,
                    timers: &mut self.recovery,
                    sample,
                };
                let result = [
                    (LIFE_FLASK_SLOT, life_binding, &mut self.health_state),
                    (MANA_FLASK_SLOT, mana_binding, &mut self.mana_state),
                ]
                .into_iter()
                .try_for_each(|(slot, binding, state)| {
                    maybe_fire(process, slot, binding, state, &mut tick, &mut sample_fresh)
                });
                match result {
                    Ok(()) => {}
                    Err(DispatchError::Validation(error)) => return Ok(self.bad_sample(error)),
                    Err(DispatchError::Input(error)) => return Err(error),
                }
                match self.custom_rules.tick_poe2(Poe2RuleTick {
                    process,
                    session,
                    vitals,
                    area: &self.runtime.area,
                    bindings: &self.bindings,
                    flasks: RuleFlasks {
                        recovery: &mut self.recovery,
                        states: [&mut self.health_state, &mut self.mana_state],
                        locks,
                        charges,
                        lock_probe: &mut self.runtime.flask_probe,
                        charge_probe: &self.runtime.charge_probe,
                        charge_cache: &mut self.runtime.charge_cache,
                    },
                    now: started,
                }) {
                    Ok(()) => {}
                    Err(DispatchError::Validation(error)) => return Ok(self.bad_sample(error)),
                    Err(DispatchError::Input(error)) => {
                        eprintln!("Custom rule input failed: {error}")
                    }
                }
                if self.custom_rules.holding() {
                    self.recovery.cancel_reactions();
                }
            }
            Err(error) => return Ok(self.bad_sample(error)),
        }
        Ok(TickOutcome::Status("ENABLED"))
    }
}

fn area_status(area: &AreaInfo, config: &Config) -> &'static str {
    if area.is_town {
        "PAUSED (town)"
    } else if area.is_hideout && !config.general.enable_in_hideout {
        "PAUSED (hideout)"
    } else {
        "ENABLED"
    }
}

fn player_is_dead(health: VitalPool) -> bool {
    health.current <= 0
}

fn ci_like_defense(health: VitalPool, energy_shield: Option<VitalPool>) -> bool {
    health.total == 1 && energy_shield.is_some_and(|es| es.total > 0)
}

#[derive(Clone, Copy)]
struct FlaskSample {
    vitals: LiveVitals,
    locks: FlaskLocks,
    charges: FlaskChargeSnapshot,
}

struct FlaskUse {
    percent: f32,
    reading: FlaskReading,
}

fn recovery_percent(slot: usize, decision: RecoveryDecision, vitals: LiveVitals) -> Option<f32> {
    match slot {
        LIFE_FLASK_SLOT if decision.life => vitals.health.percentage(),
        MANA_FLASK_SLOT if decision.mana => vitals.mana?.percentage(),
        _ => None,
    }
}

fn verify_recovery_flask(
    slot: usize,
    decision: RecoveryDecision,
    expected: FlaskChargeState,
    current: FlaskSample,
) -> Option<FlaskUse> {
    let percent = recovery_percent(slot, decision, current.vitals)?;
    let reading = verified_reading(
        slot,
        current.vitals,
        current.locks,
        current.charges,
        Some(expected),
    )?;
    Some(FlaskUse { percent, reading })
}

struct PresetTick<'a> {
    config: &'a Config,
    decision: RecoveryDecision,
    started: Instant,
    timers: &'a mut RecoveryTimers,
    sample: FlaskSample,
}

fn maybe_fire(
    process: &Process,
    slot: usize,
    binding: KeyBinding,
    state: &mut FlaskState,
    tick: &mut PresetTick<'_>,
    sample_fresh: impl FnOnce() -> io::Result<Option<FlaskSample>>,
) -> Result<(), DispatchError> {
    let label = super::flasks::FLASK_SLOT_NAMES[slot];
    let sample = tick.sample;
    if recovery_percent(slot, tick.decision, sample.vitals).is_none() {
        state.clear_block_notice();
        return Ok(());
    }

    if sample.locks.slots[slot] || !state.ready() {
        return Ok(());
    }

    let charge_state = sample.charges.slots.get(slot).copied().flatten();
    if !flask_has_usable_charges(label, slot, charge_state, state) {
        return Ok(());
    }
    let charge_state = charge_state.expect("usable charge state must exist");

    // The tick sample only selects a candidate. Recheck its threshold, effect,
    // charges and item identity in the dispatcher's focus-guarded preflight.
    let outcome = dispatch(process, ActionRequest::flask(slot, binding), || {
        let Some(fresh) = sample_fresh()? else {
            tick.timers.cancel_reactions();
            return Ok(None);
        };
        let current = tick.timers.update(tick.config, fresh.vitals, tick.started);
        Ok(verify_recovery_flask(slot, current, charge_state, fresh)
            .map(|usage| (usage, current.critical)))
    })?;
    if let Dispatch::Sent {
        validated: (validated, critical),
        sent_at,
    } = outcome
    {
        let life = slot == LIFE_FLASK_SLOT;
        let config = tick.config;
        let threshold = if life && critical {
            config.health.critical_percent
        } else {
            tick.timers.thresholds()[slot].unwrap_or(if life {
                config.health.threshold_percent
            } else {
                config.mana.threshold_percent
            })
        };
        println!(
            "{label} flask: {:.1}% <= {:.1}% -> {} (charges {}/{})",
            validated.percent,
            threshold,
            binding.label(),
            validated.reading.charges.current,
            validated.reading.charges.per_use
        );
        state.mark_fired(sent_at, validated.reading);
        tick.timers.sent(life, sent_at, critical);
    }
    Ok(())
}

fn flask_has_usable_charges(
    label: &str,
    slot: usize,
    charges: Option<FlaskChargeState>,
    state: &mut FlaskState,
) -> bool {
    match charges {
        Some(charges) if charges.usable() => {
            state.charge_block_reported = false;
            true
        }
        Some(charges) => {
            if !state.charge_block_reported {
                println!(
                    "{label} flask blocked: {} charges, {} needed",
                    charges.current, charges.per_use
                );
                state.charge_block_reported = true;
            }
            false
        }
        None => {
            if !state.charge_block_reported {
                println!(
                    "{label} flask blocked: slot {} is empty/unreadable",
                    slot + 1
                );
                state.charge_block_reported = true;
            }
            false
        }
    }
}

#[cfg(test)]
mod tests;
