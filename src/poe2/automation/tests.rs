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
    let mut state = FlaskState::new();
    assert!(state.ready());
    state.charge_block_reported = true;

    state.mark_fired();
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

fn recovery_config() -> FlaskConfig {
    FlaskConfig {
        enabled: true,
        threshold_percent: 50.0,
    }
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
    verify_recovery_flask(MANA_FLASK_SLOT, &recovery_config(), expected, sample)
}

#[test]
fn mana_recovery_after_selection_blocks_the_flask_before_sending() {
    let mut sample = candidate_sample();
    assert_eq!(
        recovery_percent(MANA_FLASK_SLOT, &recovery_config(), sample.vitals),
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
        recovery_percent(LIFE_FLASK_SLOT, &flask, sample.vitals),
        None
    );
    assert_eq!(
        recovery_percent(MANA_FLASK_SLOT, &flask, sample.vitals),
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
    flask.enabled = false;
    assert_eq!(
        recovery_percent(MANA_FLASK_SLOT, &flask, sample.vitals),
        None
    );
    sample.vitals.health.current = 0;
    assert!(verify_mana(sample).is_none());
    sample.vitals.health = pool(1, 1);
    sample.vitals.energy_shield = Some(pool(0, 100));
    flask.enabled = true;
    flask.threshold_percent = 99.0;
    assert_eq!(
        recovery_percent(LIFE_FLASK_SLOT, &flask, sample.vitals),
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
    assert_eq!(validated.charges.current, 65);
    assert_eq!(validated.charges.per_use, 10);
}
