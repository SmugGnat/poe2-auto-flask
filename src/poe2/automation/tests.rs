use super::*;

fn pool(current: i32, total: i32) -> VitalPool {
    VitalPool {
        current,
        total,
        reserved_flat: 0,
        reserved_fraction: 0,
    }
}

#[test]
fn post_send_guard_blocks_immediate_repeat_and_clears_notice() {
    let mut state = FlaskState::default();
    assert!(state.ready());
    state.charge_block_reported = true;

    state.mark_fired(
        Instant::now(),
        verify_mana(candidate_sample()).unwrap().reading,
    );
    assert!(!state.ready());
    assert!(!state.charge_block_reported);
}

#[test]
fn death_uses_current_life_not_total_life() {
    assert!(player_is_dead(pool(0, 675)));
    assert!(player_is_dead(pool(-1, 675)));
    assert!(!player_is_dead(pool(1, 1)));
}

#[test]
fn ci_like_requires_one_total_life_and_energy_shield() {
    assert!(ci_like_defense(pool(1, 1), Some(pool(2500, 3000))));
    assert!(!ci_like_defense(pool(1, 675), Some(pool(2500, 3000))));
    assert!(!ci_like_defense(pool(1, 1), Some(pool(0, 0))));
    assert!(!ci_like_defense(pool(1, 1), None));
}

#[test]
fn depleted_energy_shield_still_counts_as_ci_like() {
    assert!(ci_like_defense(pool(1, 1), Some(pool(0, 3000))));
}

#[test]
fn custom_flasks_require_the_correct_slot_pool_charges_and_effect_state() {
    let mut vitals = LiveVitals {
        health: pool(200, 200),
        mana: Some(pool(100, 100)),
        energy_shield: None,
    };
    let flask = FlaskChargeState {
        inventory_item: 1,
        item_entity: 2,
        charges_component: 3,
        current: 10,
        per_use: 10,
    };
    let locks = FlaskLocks {
        slots: [false, true],
    };
    let mut charges = FlaskChargeSnapshot {
        slots: [Some(flask); 2],
    };
    assert_eq!(rule_flask_blocker(0, vitals, locks, charges), None);
    assert_eq!(
        rule_flask_blocker(1, vitals, locks, charges),
        Some("Flask effect already active")
    );
    assert!(rule_flask_blocker(2, vitals, locks, charges).is_some());
    vitals.mana = None;
    assert_eq!(
        rule_flask_blocker(1, vitals, locks, charges),
        Some("Mana pool unavailable")
    );
    charges.slots[0] = Some(FlaskChargeState {
        current: 9,
        ..flask
    });
    assert_eq!(
        rule_flask_blocker(0, vitals, locks, charges),
        Some("Not enough charges")
    );
    charges.slots[0] = None;
    assert_eq!(
        rule_flask_blocker(0, vitals, locks, charges),
        Some("No usable flask in this slot")
    );
}

fn recovery_config() -> Config {
    let mut config = Config::default();
    config.health.threshold_percent = 50.0;
    config.mana.threshold_percent = 50.0;
    config
}

fn candidate_sample() -> FlaskSample {
    FlaskSample {
        vitals: LiveVitals {
            health: pool(100, 100),
            mana: Some(pool(40, 100)),
            energy_shield: None,
        },
        locks: FlaskLocks { slots: [false; 2] },
        charges: FlaskChargeSnapshot {
            slots: [Some(FlaskChargeState {
                inventory_item: 1,
                item_entity: 2,
                charges_component: 3,
                current: 75,
                per_use: 10,
            }); 2],
        },
    }
}

fn verify_mana(sample: FlaskSample) -> Option<FlaskUse> {
    let expected = candidate_sample().charges.slots[MANA_FLASK_SLOT].unwrap();
    verify_recovery_flask(
        MANA_FLASK_SLOT,
        RecoveryDecision::untimed(&recovery_config(), sample.vitals),
        expected,
        sample,
    )
}

#[test]
fn mana_recovery_after_selection_blocks_the_flask_before_sending() {
    let mut sample = candidate_sample();
    assert_eq!(
        recovery_percent(
            MANA_FLASK_SLOT,
            RecoveryDecision::untimed(&recovery_config(), sample.vitals),
            sample.vitals
        ),
        Some(40.0)
    );

    sample.vitals.mana = Some(pool(95, 100));
    assert!(verify_mana(sample).is_none());
    sample.vitals.mana = Some(pool(51, 100));
    assert!(verify_mana(sample).is_none());
    sample.vitals.mana = Some(pool(50, 100));
    assert_eq!(verify_mana(sample).unwrap().percent, 50.0);
}

#[test]
fn active_effect_and_charge_changes_after_selection_block_the_flask() {
    let mut sample = candidate_sample();
    assert!(verify_mana(sample).is_some());
    sample.locks.slots[MANA_FLASK_SLOT] = true;
    assert!(verify_mana(sample).is_none());
    sample.locks.slots[MANA_FLASK_SLOT] = false;
    sample.charges.slots[MANA_FLASK_SLOT]
        .as_mut()
        .unwrap()
        .current = 9;
    assert!(verify_mana(sample).is_none());
    sample.charges.slots[MANA_FLASK_SLOT] = None;
    assert!(verify_mana(sample).is_none());
}

#[test]
fn changed_flask_identity_blocks_a_preselected_use() {
    let mut sample = candidate_sample();
    sample.charges.slots[MANA_FLASK_SLOT]
        .as_mut()
        .unwrap()
        .inventory_item += 1;
    assert!(verify_mana(sample).is_none());
    sample = candidate_sample();
    sample.charges.slots[MANA_FLASK_SLOT]
        .as_mut()
        .unwrap()
        .item_entity += 1;
    assert!(verify_mana(sample).is_none());
}

#[test]
fn recovery_thresholds_use_the_correct_pool_and_unreserved_maximum() {
    let mut sample = candidate_sample();
    let flask = recovery_config();
    assert_eq!(
        recovery_percent(
            LIFE_FLASK_SLOT,
            RecoveryDecision::untimed(&flask, sample.vitals),
            sample.vitals
        ),
        None
    );
    assert_eq!(
        recovery_percent(
            MANA_FLASK_SLOT,
            RecoveryDecision::untimed(&flask, sample.vitals),
            sample.vitals
        ),
        Some(40.0)
    );
    sample.vitals.mana.as_mut().unwrap().reserved_flat = 50;
    assert!(verify_mana(sample).is_none()); // 40/50 is 80%, above the threshold.
    sample.vitals.mana = Some(pool(50, 100));
    sample.vitals.mana.as_mut().unwrap().reserved_fraction = 2500;
    assert!(verify_mana(sample).is_none()); // 50/75 is above the threshold.
    sample.vitals.mana = None;
    assert!(verify_mana(sample).is_none());
    sample.vitals.mana = Some(pool(0, 0));
    assert!(verify_mana(sample).is_none());
}

#[test]
fn recovery_preflight_preserves_disabled_dead_and_ci_gates() {
    let mut sample = candidate_sample();
    let mut flask = recovery_config();
    flask.mana.enabled = false;
    assert_eq!(
        recovery_percent(
            MANA_FLASK_SLOT,
            RecoveryDecision::untimed(&flask, sample.vitals),
            sample.vitals
        ),
        None
    );
    sample.vitals.health.current = 0;
    assert!(verify_mana(sample).is_none());
    sample.vitals.health = pool(1, 1);
    sample.vitals.energy_shield = Some(pool(0, 100));
    flask.health.enabled = true;
    flask.health.threshold_percent = 99.0;
    assert_eq!(
        recovery_percent(
            LIFE_FLASK_SLOT,
            RecoveryDecision::untimed(&flask, sample.vitals),
            sample.vitals
        ),
        None
    );
    assert!(verify_mana(sample).is_some());
}

#[test]
fn sent_flask_details_come_from_the_fresh_sample() {
    let mut sample = candidate_sample();
    sample.vitals.mana = Some(pool(49, 100));
    sample.charges.slots[MANA_FLASK_SLOT]
        .as_mut()
        .unwrap()
        .current = 65;
    let validated = verify_mana(sample).unwrap();
    assert_eq!(validated.percent, 49.0);
    assert_eq!(validated.reading.pool.current, 49);
    assert_eq!(validated.reading.charges.current, 65);
    assert_eq!(validated.reading.charges.per_use, 10);
}

#[test]
fn unchanged_feedback_blocks_repeats_and_each_pool_settles_independently() {
    let sent = Instant::now();
    let later = sent + Duration::from_secs(5);
    let mut sample = candidate_sample();
    let mut life = FlaskState::default();
    let mut mana = FlaskState::default();
    life.mark_fired(
        sent,
        FlaskReading::from_slot(LIFE_FLASK_SLOT, sample.vitals, sample.charges).unwrap(),
    );
    mana.mark_fired(sent, verify_mana(sample).unwrap().reading);
    life.observe(LIFE_FLASK_SLOT, later, sample);
    mana.observe(MANA_FLASK_SLOT, later, sample);
    assert!(!life.ready() && !mana.ready());

    sample.vitals.health.current -= 10;
    life.observe(LIFE_FLASK_SLOT, later, sample);
    mana.observe(MANA_FLASK_SLOT, later, sample);
    assert!(life.ready() && !mana.ready());

    // Above-threshold recovery still acknowledges a previous Mana use.
    sample.vitals.mana = Some(pool(90, 100));
    mana.observe(MANA_FLASK_SLOT, later, sample);
    assert!(mana.ready());
    assert!(verify_mana(sample).is_none());
}

#[test]
fn spent_charges_settle_without_overriding_a_real_flask_lock() {
    let sent = Instant::now();
    let mut sample = candidate_sample();
    let mut mana = FlaskState::default();
    mana.mark_fired(sent, verify_mana(sample).unwrap().reading);
    sample.charges.slots[MANA_FLASK_SLOT]
        .as_mut()
        .unwrap()
        .current -= 10;
    sample.locks.slots[MANA_FLASK_SLOT] = true;
    mana.observe(MANA_FLASK_SLOT, sent + Duration::from_millis(250), sample);
    assert!(mana.ready());
    assert!(verify_mana(sample).is_none());
    sample.locks.slots[MANA_FLASK_SLOT] = false;
    assert!(verify_mana(sample).is_some());
}

#[test]
fn missing_feedback_cannot_release_a_guard_but_a_replacement_has_no_old_history() {
    let sent = Instant::now();
    let later = sent + Duration::from_secs(2);
    let mut sample = candidate_sample();
    let mut mana = FlaskState::default();
    mana.mark_fired(sent, verify_mana(sample).unwrap().reading);
    sample.vitals.mana = None;
    mana.observe(MANA_FLASK_SLOT, later, sample);
    assert!(!mana.ready());

    sample = candidate_sample();
    sample.charges.slots[MANA_FLASK_SLOT] = None;
    mana.observe(MANA_FLASK_SLOT, later, sample);
    assert!(!mana.ready());

    sample = candidate_sample();
    sample.charges.slots[MANA_FLASK_SLOT]
        .as_mut()
        .unwrap()
        .item_entity += 1;
    mana.observe(MANA_FLASK_SLOT, later, sample);
    assert!(mana.ready());
    assert!(verify_mana(sample).is_none());
}

#[test]
fn rule_and_preset_share_the_verified_charges_and_resource_baseline() {
    let sent = Instant::now();
    let initial = candidate_sample();
    let mut fresh = initial;
    fresh.vitals.mana = Some(pool(45, 100));
    fresh.charges.slots[MANA_FLASK_SLOT]
        .as_mut()
        .unwrap()
        .current -= 10;
    let reading = verified_reading(
        MANA_FLASK_SLOT,
        fresh.vitals,
        fresh.locks,
        fresh.charges,
        initial.charges.slots[MANA_FLASK_SLOT],
    )
    .unwrap();
    let mut mana = FlaskState::default();
    mana.mark_fired(sent, reading);
    mana.observe(MANA_FLASK_SLOT, sent + Duration::from_secs(2), fresh);
    assert!(!mana.ready());
    fresh.vitals.mana = Some(pool(44, 100));
    mana.observe(MANA_FLASK_SLOT, sent + Duration::from_secs(3), fresh);
    assert!(mana.ready());
}

#[test]
fn input_failure_backoff_expires_without_game_feedback() {
    let now = Instant::now();
    let mut state = FlaskState {
        guard: Some(FlaskGuard::InputError(now)),
        ..Default::default()
    };
    state.observe(LIFE_FLASK_SLOT, now, candidate_sample());
    assert!(!state.ready());
    state.observe(
        LIFE_FLASK_SLOT,
        now + INPUT_ERROR_BACKOFF,
        candidate_sample(),
    );
    assert!(state.ready());
}

#[test]
fn critical_candidate_must_still_qualify_at_preflight() {
    let mut config = recovery_config();
    config.health.critical_enabled = true;
    config.health.reaction_delay.enabled = true;
    config.health.repeat_interval.enabled = true;
    let mut timers = RecoveryTimers::default();
    let mut sample = candidate_sample();
    let expected = sample.charges.slots[LIFE_FLASK_SLOT].unwrap();
    let now = Instant::now();
    timers.update(&config, sample.vitals, now);
    timers.sent(true, now, false);
    let next = now + Duration::from_millis(200);
    sample.vitals.health.current = 25;
    let decision = timers.update(&config, sample.vitals, next);
    assert!(decision.critical && decision.life);
    sample.locks.slots[LIFE_FLASK_SLOT] = true;
    assert!(verify_recovery_flask(LIFE_FLASK_SLOT, decision, expected, sample).is_none());
    sample.locks.slots[LIFE_FLASK_SLOT] = false;
    sample.vitals.health.current = 26;
    let fresh = timers.update(&config, sample.vitals, next);
    assert!(verify_recovery_flask(LIFE_FLASK_SLOT, fresh, expected, sample).is_none());
}
