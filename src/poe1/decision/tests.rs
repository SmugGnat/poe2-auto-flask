//! Regression tests for the PoE1 decision module.
use crate::game_state::VitalPool;
use crate::poe1::flasks::FlaskSlot;
use crate::poe1::recovery::RecoveryKind;
use crate::poe1::types::UniqueFlask;

use super::*;

fn slot(kind: FlaskType, charges: i32, cost: Option<i32>) -> Option<FlaskSlot> {
    Some(FlaskSlot {
        item_path: "Metadata/Items/Flasks/Test".into(),
        flask_type: kind,
        unique: None,
        current_charges: charges,
        raw_per_use: 15,
        effective_per_use: cost,
        recovery: RecoveryKind::Gradual,
    })
}
fn setup() -> (Config, LiveVitals, FlaskSnapshot, EffectsSnapshot) {
    let config = Config::default();
    let vital = |current, total| VitalPool {
        current,
        total,
        reserved_flat: 0,
        reserved_fraction: 0,
    };
    (
        config,
        LiveVitals {
            health: vital(40, 100),
            mana: Some(vital(80, 100)),
            energy_shield: None,
        },
        FlaskSnapshot {
            slots: std::array::from_fn(|_| None),
        },
        EffectsSnapshot {
            slots_active: [false; FLASK_SLOT_COUNT],
            effects: Vec::new(),
        },
    )
}

#[test]
fn duplicate_life_flasks_prefer_more_uses() {
    let (config, vitals, mut flasks, effects) = setup();
    flasks.slots[0] = slot(FlaskType::Life, 45, Some(15));
    flasks.slots[1] = slot(FlaskType::Life, 60, Some(15));
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        Some(1)
    );
}

#[test]
fn manual_belt_slot_preserves_other_flask_bindings_and_priority() {
    for manual_slot in 0..FLASK_SLOT_COUNT {
        let (mut config, mut vitals, mut flasks, mut effects) = setup();
        let mut remaining = (0..FLASK_SLOT_COUNT).filter(|&slot| slot != manual_slot);
        let life = remaining.next().unwrap();
        let mana = remaining.next().unwrap();
        let granite = remaining.next().unwrap();
        flasks.slots[life] = slot(FlaskType::Life, 45, Some(15));
        flasks.slots[mana] = slot(FlaskType::Mana, 45, Some(15));
        flasks.slots[granite] = slot(FlaskType::Granite, 60, Some(30));
        config.poe1.utility.granite = true;
        vitals.mana.as_mut().unwrap().current = 10;
        // A manual tincture remains absent from flask policy, even when active.
        effects.slots_active[manual_slot] = true;

        assert_eq!(
            choose_action(&config, vitals, &flasks, &effects, true),
            Some(life)
        );
        vitals.health.current = 100;
        assert_eq!(
            choose_action(&config, vitals, &flasks, &effects, true),
            Some(mana)
        );
        vitals.mana.as_mut().unwrap().current = 100;
        assert_eq!(
            choose_action(&config, vitals, &flasks, &effects, true),
            Some(granite)
        );
        flasks.slots[granite] = None;
        assert_eq!(
            choose_action(&config, vitals, &flasks, &effects, true),
            None
        );
    }
}

#[test]
fn equal_uses_prefer_charges_then_first_slot() {
    let (config, vitals, mut flasks, effects) = setup();
    flasks.slots[0] = slot(FlaskType::Life, 45, Some(15));
    flasks.slots[1] = slot(FlaskType::Life, 48, Some(15));
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        Some(1)
    );
    flasks.slots[0] = slot(FlaskType::Life, 48, Some(15));
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        Some(0)
    );
}

#[test]
fn active_duplicate_blocks_entire_type() {
    let (config, vitals, mut flasks, mut effects) = setup();
    flasks.slots[0] = slot(FlaskType::Life, 45, Some(15));
    flasks.slots[1] = slot(FlaskType::Life, 60, Some(15));
    effects.slots_active[0] = true;
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        None
    );
}

#[test]
fn no_effective_cost_never_authorizes_input() {
    let (config, vitals, mut flasks, effects) = setup();
    flasks.slots[0] = slot(FlaskType::Life, 45, None);
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        None
    );
}

#[test]
fn utility_matches_type_not_slot_and_remains_opt_in() {
    let (mut config, mut vitals, mut flasks, effects) = setup();
    vitals.health.current = 100;
    flasks.slots[3] = slot(FlaskType::Quicksilver, 50, Some(30));
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        None
    );
    config.poe1.utility.quicksilver = true;
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        Some(3)
    );
}

#[test]
fn movement_gate_only_restricts_quicksilver_not_other_flasks() {
    let (mut config, mut vitals, mut flasks, effects) = setup();
    vitals.health.current = 100;
    config.poe1.utility.quicksilver = true;
    config.poe1.quicksilver_min_run_ms = 750;
    flasks.slots[3] = slot(FlaskType::Quicksilver, 50, Some(30));
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, false),
        None
    );
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        Some(3)
    );
    // A different enabled utility still works when standing still.
    config.poe1.utility.jade = true;
    flasks.slots[2] = slot(FlaskType::Jade, 60, Some(30));
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, false),
        Some(2)
    );
}

#[test]
fn jade_and_silver_recognize_type_not_inventory_slot() {
    let (mut config, mut vitals, mut flasks, effects) = setup();
    vitals.health.current = 100;
    config.poe1.utility.jade = true;
    config.poe1.utility.silver = true;
    flasks.slots[0] = slot(FlaskType::Jade, 60, Some(30));
    flasks.slots[4] = slot(FlaskType::Silver, 60, Some(40));
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        Some(0)
    );
    flasks.slots[0] = None;
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        Some(4)
    );
}

#[test]
fn rarity_thresholds_include_unique_bosses() {
    use crate::poe1::config::{MinimumRarity, NearbyRule};
    use crate::poe1::nearby::{NearbyMonster, Rarity};
    use std::time::Duration;

    let (mut config, mut vitals, mut flasks, effects) = setup();
    vitals.health.current = 100;
    config.poe1.utility.granite = true;
    flasks.slots[2] = slot(FlaskType::Granite, 45, Some(30));
    config.poe1.nearby.insert(
        FlaskType::Granite,
        NearbyRule {
            enabled: true,
            radius: 60,
            minimum_count: 1,
            minimum_rarity: MinimumRarity::Rare,
        },
    );
    let mut census = NearbySnapshot {
        awake_nodes: 1,
        candidate_monsters: 1,
        scan_wall: Duration::ZERO,
        corpses: Vec::new(),
        nearby: vec![NearbyMonster {
            rarity: Rarity::Unique,
            distance_squared: 25.0 * 25.0,
        }],
    };
    assert!(needs_nearby(&config, vitals, &flasks, &effects, true));
    assert_eq!(
        choose_action_with_nearby(&config, vitals, &flasks, &effects, true, None),
        None
    );
    assert_eq!(
        choose_action_with_nearby(&config, vitals, &flasks, &effects, true, Some(&census)),
        Some(2)
    );
    census.nearby[0].rarity = Rarity::Normal;
    assert_eq!(
        choose_action_with_nearby(&config, vitals, &flasks, &effects, true, Some(&census)),
        None
    );
    config
        .poe1
        .nearby
        .get_mut(&FlaskType::Granite)
        .unwrap()
        .minimum_rarity = MinimumRarity::Normal;
    assert_eq!(
        choose_action_with_nearby(&config, vitals, &flasks, &effects, true, Some(&census)),
        Some(2)
    );
}

#[test]
fn count_radius_and_failed_scans_block_only_proximity_gated_flasks() {
    use crate::poe1::config::{MinimumRarity, NearbyRule};
    use crate::poe1::nearby::{NearbyMonster, Rarity};
    use std::time::Duration;

    let (mut config, mut vitals, mut flasks, effects) = setup();
    vitals.health.current = 100;
    config.poe1.utility.granite = true;
    config.poe1.utility.jade = true;
    flasks.slots[1] = slot(FlaskType::Granite, 70, Some(30));
    flasks.slots[3] = slot(FlaskType::Jade, 60, Some(30));
    config.poe1.nearby.insert(
        FlaskType::Granite,
        NearbyRule {
            enabled: true,
            radius: 60,
            minimum_count: 2,
            minimum_rarity: MinimumRarity::Normal,
        },
    );
    let census = NearbySnapshot {
        awake_nodes: 1,
        candidate_monsters: 1,
        scan_wall: Duration::ZERO,
        corpses: Vec::new(),
        nearby: vec![NearbyMonster {
            rarity: Rarity::Unique,
            distance_squared: 70.0 * 70.0,
        }],
    };
    assert_eq!(
        choose_action_with_nearby(&config, vitals, &flasks, &effects, true, Some(&census)),
        Some(3)
    );
    config.poe1.utility.jade = false;
    assert_eq!(
        choose_action_with_nearby(&config, vitals, &flasks, &effects, true, Some(&census)),
        None
    );
    assert_eq!(
        choose_action_with_nearby(&config, vitals, &flasks, &effects, true, None),
        None
    );
    // Emergency flask remains eligible even if the census is unavailable.
    vitals.health.current = 20;
    flasks.slots[0] = slot(FlaskType::Life, 45, Some(15));
    assert!(!needs_nearby(&config, vitals, &flasks, &effects, true));
    assert_eq!(
        choose_action_with_nearby(&config, vitals, &flasks, &effects, true, None),
        Some(0)
    );
}

#[test]
fn duplicate_quicksilvers_round_robin_without_slot_settings() {
    let (mut config, mut vitals, mut flasks, mut effects) = setup();
    let mut rotation = FlaskRotation::default();
    vitals.health.current = 100;
    config.poe1.utility.quicksilver = true;
    flasks.slots[1] = slot(FlaskType::Quicksilver, 45, Some(30));
    flasks.slots[4] = slot(FlaskType::Quicksilver, 90, Some(30));
    // First use chooses the better-filled flask; then switches to the
    // other eligible copy, even if it has fewer remaining whole uses.
    let choose = |flasks: &FlaskSnapshot, effects: &EffectsSnapshot, rotation: &FlaskRotation| {
        choose_action_rotating_with_nearby(&config, vitals, flasks, effects, true, None, rotation)
    };
    assert_eq!(choose(&flasks, &effects, &rotation), Some(4));
    rotation.record(4, FlaskType::Quicksilver);
    effects.slots_active[4] = true;
    assert_eq!(choose(&flasks, &effects, &rotation), None);
    effects.slots_active[4] = false;
    assert_eq!(choose(&flasks, &effects, &rotation), Some(1));
    rotation.record(1, FlaskType::Quicksilver);
    assert_eq!(choose(&flasks, &effects, &rotation), Some(4));
    // No more charges in flask 4: never select it on the next rotation.
    flasks.slots[4] = slot(FlaskType::Quicksilver, 10, Some(30));
    assert_eq!(choose(&flasks, &effects, &rotation), Some(1));
}

#[test]
fn duplicate_life_flasks_rotate_when_effect_is_no_longer_active() {
    let (config, vitals, mut flasks, mut effects) = setup();
    let mut rotation = FlaskRotation::default();
    flasks.slots[0] = slot(FlaskType::Life, 45, Some(15));
    flasks.slots[1] = slot(FlaskType::Life, 60, Some(15));
    let choose = |effects: &EffectsSnapshot, rotation: &FlaskRotation| {
        choose_action_rotating_with_nearby(&config, vitals, &flasks, effects, true, None, rotation)
    };
    assert_eq!(choose(&effects, &rotation), Some(1));
    rotation.record(1, FlaskType::Life);
    effects.slots_active[1] = true;
    assert_eq!(choose(&effects, &rotation), None);
    effects.slots_active[1] = false;
    assert_eq!(choose(&effects, &rotation), Some(0));
    rotation.record(0, FlaskType::Life);
    assert_eq!(choose(&effects, &rotation), Some(1));
}

#[test]
fn one_usable_duplicate_or_changed_slot_still_works() {
    let (mut config, mut vitals, mut flasks, effects) = setup();
    let mut rotation = FlaskRotation::default();
    vitals.health.current = 100;
    config.poe1.utility.quicksilver = true;
    flasks.slots[2] = slot(FlaskType::Quicksilver, 75, Some(30));
    flasks.slots[4] = slot(FlaskType::Quicksilver, 25, Some(30));
    rotation.record(2, FlaskType::Quicksilver);
    assert_eq!(
        choose_action_rotating_with_nearby(
            &config, vitals, &flasks, &effects, true, None, &rotation,
        ),
        Some(2)
    );
    flasks.slots[2] = None;
    flasks.slots[0] = slot(FlaskType::Quicksilver, 75, Some(30));
    assert_eq!(
        choose_action_rotating_with_nearby(
            &config, vitals, &flasks, &effects, true, None, &rotation,
        ),
        Some(0)
    );
}

#[test]
fn normal_mapping_rotates_regular_and_conditional_life_at_low_life() {
    let (mut config, mut vitals, mut flasks, effects) = setup();
    config.health.threshold_percent = 50.0;
    vitals.health.current = 45;
    let mut rotation = FlaskRotation::default();
    flasks.slots[0] = slot(FlaskType::Life, 45, Some(15));
    flasks.slots[1] = slot(FlaskType::Life, 45, Some(15));
    flasks.slots[1].as_mut().unwrap().recovery = RecoveryKind::InstantOnLowLife;
    assert_eq!(
        choose_action_rotating_with_nearby(
            &config, vitals, &flasks, &effects, true, None, &rotation,
        ),
        Some(0)
    );
    rotation.record(0, FlaskType::Life);
    assert_eq!(
        choose_action_rotating_with_nearby(
            &config, vitals, &flasks, &effects, true, None, &rotation,
        ),
        Some(1)
    );
    rotation.record(1, FlaskType::Life);
    assert_eq!(
        choose_action_rotating_with_nearby(
            &config, vitals, &flasks, &effects, true, None, &rotation,
        ),
        Some(0)
    );
}

#[test]
fn instant_on_low_life_does_not_fire_at_55_percent_even_if_config_is_60() {
    let (mut config, mut vitals, mut flasks, effects) = setup();
    config.health.threshold_percent = 60.0;
    vitals.health.current = 55;
    flasks.slots[1] = slot(FlaskType::Life, 45, Some(15));
    flasks.slots[1].as_mut().unwrap().recovery = RecoveryKind::InstantOnLowLife;
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        None
    );
    flasks.slots[0] = slot(FlaskType::Life, 45, Some(15));
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        Some(0)
    );
    flasks.slots[0] = None;
    vitals.health.current = 50;
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        Some(1)
    );
}

#[test]
fn emergency_bypasses_real_gradual_life_recovery_only_below_floor() {
    use crate::poe1::buffs::Effect;
    let (mut config, mut vitals, mut flasks, mut effects) = setup();
    config.health.threshold_percent = 50.0;
    flasks.slots[0] = slot(FlaskType::Life, 45, Some(15));
    flasks.slots[1] = slot(FlaskType::Life, 45, Some(15));
    flasks.slots[1].as_mut().unwrap().recovery = RecoveryKind::InstantOnLowLife;
    effects.slots_active[0] = true;
    effects.effects.push(Effect {
        name: "flask_life".into(),
        flask_slot: Some(0),
        buff_type: 4,
        time_left: 2.0,
        counter: Default::default(),
    });
    vitals.health.current = 40;
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        None
    );
    vitals.health.current = 26;
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        None
    );
    vitals.health.current = 25;
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        Some(1)
    );
    assert_eq!(
        choose_action_rotating_guarded(
            &config,
            vitals,
            &flasks,
            &effects,
            true,
            None,
            &FlaskRotation::default(),
            false,
            RecoveryDecision::untimed(&config, vitals),
        ),
        None
    );
    effects.slots_active[1] = true;
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        None
    );
}

#[test]
fn emergency_requires_true_instant_not_partial_or_unverified_flask() {
    use crate::poe1::buffs::Effect;
    let (config, mut vitals, mut flasks, mut effects) = setup();
    flasks.slots[0] = slot(FlaskType::Life, 45, Some(15));
    flasks.slots[1] = slot(FlaskType::Life, 45, Some(15));
    effects.slots_active[0] = true;
    effects.effects.push(Effect {
        name: "flask_life".into(),
        flask_slot: Some(0),
        buff_type: 4,
        time_left: 2.0,
        counter: Default::default(),
    });
    vitals.health.current = 20;
    for kind in [RecoveryKind::Gradual, RecoveryKind::PartialInstant] {
        flasks.slots[1].as_mut().unwrap().recovery = kind;
        assert_eq!(
            choose_action(&config, vitals, &flasks, &effects, true),
            None
        );
    }
    flasks.slots[1].as_mut().unwrap().recovery = RecoveryKind::Instant;
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        Some(1)
    );
    // Virtual effects from key settling never count as a real active
    // recovery effect and cannot authorize a bypass on their own.
    effects.effects.clear();
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        None
    );
}

#[test]
fn outstanding_life_input_does_not_suppress_nearby_utility_scanning() {
    use crate::poe1::buffs::Effect;
    use crate::poe1::config::NearbyRule;
    let (mut config, mut vitals, mut flasks, mut effects) = setup();
    config.poe1.utility.granite = true;
    config
        .poe1
        .nearby
        .insert(FlaskType::Granite, NearbyRule::default());
    config.health.threshold_percent = 50.0;
    vitals.health.current = 20;
    flasks.slots[0] = slot(FlaskType::Life, 45, Some(15));
    flasks.slots[1] = slot(FlaskType::Life, 45, Some(15));
    flasks.slots[1].as_mut().unwrap().recovery = RecoveryKind::Instant;
    flasks.slots[2] = slot(FlaskType::Granite, 60, Some(30));
    effects.slots_active[0] = true;
    effects.effects.push(Effect {
        name: "flask_life".into(),
        flask_slot: Some(0),
        buff_type: 4,
        time_left: 2.0,
        counter: Default::default(),
    });
    let recovery = RecoveryDecision::untimed(&config, vitals);
    assert!(!needs_nearby_guarded(
        &config, vitals, &flasks, &effects, true, true, recovery,
    ));
    assert!(needs_nearby_guarded(
        &config, vitals, &flasks, &effects, true, false, recovery,
    ));

    let waiting = RecoveryDecision {
        life: false,
        ..recovery
    };
    assert!(needs_nearby_guarded(
        &config, vitals, &flasks, &effects, true, true, waiting,
    ));
}

#[test]
fn mana_does_not_gain_life_emergency_bypass() {
    use crate::poe1::buffs::Effect;
    let (mut config, mut vitals, mut flasks, mut effects) = setup();
    config.health.enabled = false;
    vitals.mana.as_mut().unwrap().current = 10;
    flasks.slots[0] = slot(FlaskType::Mana, 45, Some(15));
    flasks.slots[1] = slot(FlaskType::Mana, 45, Some(15));
    flasks.slots[1].as_mut().unwrap().recovery = RecoveryKind::Instant;
    effects.slots_active[0] = true;
    effects.effects.push(Effect {
        name: "flask_mana".into(),
        flask_slot: Some(0),
        buff_type: 4,
        time_left: 2.0,
        counter: Default::default(),
    });
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        None
    );
}

#[test]
fn mana_threshold_uses_unreserved_pool() {
    let (config, mut vitals, mut flasks, effects) = setup();
    let mana = vitals.mana.as_mut().unwrap();
    mana.total = 1234;
    mana.reserved_flat = 1102;
    mana.current = 30;
    flasks.slots[1] = slot(FlaskType::Mana, 40, Some(15));
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        Some(1)
    );
}

#[test]
fn rejects_dead_or_ci_like_health() {
    let (config, mut vitals, mut flasks, effects) = setup();
    flasks.slots[0] = slot(FlaskType::Life, 45, Some(15));
    vitals.health.current = 0;
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        None
    );
    vitals.health.total = 1;
    vitals.health.current = 1;
    vitals.energy_shield = Some(VitalPool {
        total: 2000,
        current: 1000,
        reserved_flat: 0,
        reserved_fraction: 0,
    });
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        None
    );
}

#[test]
fn writhing_jar_is_opt_in_and_does_not_use_generic_hybrid_recovery() {
    let (mut config, mut vitals, mut flasks, effects) = setup();
    vitals.health.current = 100;
    vitals.mana.as_mut().unwrap().current = 100;
    flasks.slots[1] = slot(FlaskType::Hybrid, 40, Some(16));
    // An ordinary Hallowed Hybrid Flask cannot activate even with enough charges.
    config.poe1.unique.writhing_jar = true;
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        None
    );
    flasks.slots[1].as_mut().unwrap().unique = Some(UniqueFlask::WrithingJar);
    config.poe1.unique.writhing_jar = false;
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        None
    );
    config.poe1.unique.writhing_jar = true;
    assert!(enabled_demand(
        &config,
        RecoveryDecision::untimed(&config, vitals)
    ));
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        Some(1)
    );
    flasks.slots[1].as_mut().unwrap().current_charges = 15;
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        None
    );
    flasks.slots[1].as_mut().unwrap().effective_per_use = None;
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        None
    );
}

#[test]
fn writhing_jar_nearby_gate_is_optional_and_uses_shared_census() {
    use crate::poe1::config::{MinimumRarity, NearbyRule, UniqueConditions};
    use crate::poe1::nearby::{NearbyMonster, Rarity};
    use std::time::Duration;

    let (mut config, mut vitals, mut flasks, mut effects) = setup();
    vitals.health.current = 100;
    vitals.mana.as_mut().unwrap().current = 100;
    config.poe1.unique.writhing_jar = true;
    flasks.slots[2] = slot(FlaskType::Hybrid, 40, Some(16));
    flasks.slots[2].as_mut().unwrap().unique = Some(UniqueFlask::WrithingJar);
    // No configured proximity: eligible without any census.
    assert_eq!(
        choose_action_with_nearby(&config, vitals, &flasks, &effects, true, None),
        Some(2)
    );
    assert!(!needs_nearby(&config, vitals, &flasks, &effects, true));
    config.poe1.unique_conditions.insert(
        UniqueFlask::WrithingJar,
        UniqueConditions {
            nearby: Some(NearbyRule {
                enabled: true,
                radius: 60,
                minimum_count: 1,
                minimum_rarity: MinimumRarity::Normal,
            }),
        },
    );
    assert!(needs_nearby(&config, vitals, &flasks, &effects, true));
    assert_eq!(
        choose_action_with_nearby(&config, vitals, &flasks, &effects, true, None),
        None
    );
    let census = NearbySnapshot {
        awake_nodes: 1,
        candidate_monsters: 1,
        scan_wall: Duration::ZERO,
        corpses: Vec::new(),
        nearby: vec![NearbyMonster {
            rarity: Rarity::Normal,
            distance_squared: 40.0 * 40.0,
        }],
    };
    assert_eq!(
        choose_action_with_nearby(&config, vitals, &flasks, &effects, true, Some(&census)),
        Some(2)
    );
    // Active effect or pending send blocks the same slot.
    effects.slots_active[2] = true;
    assert_eq!(
        choose_action_with_nearby(&config, vitals, &flasks, &effects, true, Some(&census)),
        None
    );
    effects.slots_active[2] = false;
    config
        .poe1
        .unique_conditions
        .get_mut(&UniqueFlask::WrithingJar)
        .unwrap()
        .nearby
        .as_mut()
        .unwrap()
        .enabled = false;
    assert_eq!(
        choose_action_with_nearby(&config, vitals, &flasks, &effects, true, None),
        Some(2)
    );
}

#[test]
fn life_recovery_keeps_priority_over_enabled_writhing_jar() {
    let (mut config, vitals, mut flasks, effects) = setup();
    config.poe1.unique.writhing_jar = true;
    flasks.slots[0] = slot(FlaskType::Hybrid, 40, Some(16));
    flasks.slots[0].as_mut().unwrap().unique = Some(UniqueFlask::WrithingJar);
    flasks.slots[1] = slot(FlaskType::Life, 40, Some(15));
    assert_eq!(
        choose_action(&config, vitals, &flasks, &effects, true),
        Some(1)
    );
}

#[test]
fn recovery_wait_applies_to_duplicate_life_slots_without_blocking_mana() {
    use crate::config::TimeRange;
    use crate::recovery::RecoveryTimers;
    use std::time::{Duration, Instant};

    let (mut config, mut vitals, mut flasks, effects) = setup();
    let repeat = TimeRange {
        enabled: true,
        min_ms: 500,
        max_ms: 500,
    };
    config.health.repeat_interval = repeat;
    config.mana.repeat_interval = repeat;
    vitals.mana.as_mut().unwrap().current = 10;
    flasks.slots[0] = slot(FlaskType::Life, 45, Some(15));
    flasks.slots[1] = slot(FlaskType::Life, 60, Some(15));
    flasks.slots[2] = slot(FlaskType::Mana, 45, Some(15));
    let mut timers = RecoveryTimers::default();
    let now = Instant::now();
    let rotation = FlaskRotation::default();
    let choose = |recovery| {
        choose_action_rotating_guarded(
            &config, vitals, &flasks, &effects, true, None, &rotation, true, recovery,
        )
    };
    assert_eq!(choose(timers.update(&config, vitals, now)), Some(1));
    timers.sent(true, now, false);
    let waiting = now + Duration::from_millis(100);
    assert_eq!(choose(timers.update(&config, vitals, waiting)), Some(2));
    timers.sent(false, waiting, false);
    let both_waiting = timers.update(&config, vitals, waiting);
    assert_eq!(choose(both_waiting), None);
    assert!(!enabled_demand(&config, both_waiting));
    let life_ready = now + Duration::from_millis(500);
    assert_eq!(choose(timers.update(&config, vitals, life_ready)), Some(1));
}

#[test]
fn critical_above_normal_threshold_still_requires_an_instant_flask_during_active_recovery() {
    use crate::poe1::buffs::Effect;
    use crate::recovery::RecoveryTimers;
    use std::time::Instant;

    let (mut config, mut vitals, mut flasks, mut effects) = setup();
    config.health.threshold_percent = 35.0;
    config.health.critical_enabled = true;
    config.health.critical_percent = 60.0;
    vitals.health.current = 55;
    flasks.slots[0] = slot(FlaskType::Life, 45, Some(15));
    flasks.slots[1] = slot(FlaskType::Life, 45, Some(15));
    effects.slots_active[0] = true;
    effects.effects.push(Effect {
        name: "flask_life".into(),
        flask_slot: Some(0),
        buff_type: 4,
        time_left: 2.0,
        counter: Default::default(),
    });
    let critical = RecoveryTimers::default().update(&config, vitals, Instant::now());
    assert!(critical.critical);
    let rotation = FlaskRotation::default();
    let choose = |flasks: &FlaskSnapshot| {
        choose_action_rotating_guarded(
            &config, vitals, flasks, &effects, true, None, &rotation, true, critical,
        )
    };

    assert!(enabled_demand(&config, critical));
    for kind in [RecoveryKind::PartialInstant, RecoveryKind::InstantOnLowLife] {
        flasks.slots[1].as_mut().unwrap().recovery = kind;
        assert_eq!(choose(&flasks), None);
    }
    flasks.slots[1].as_mut().unwrap().recovery = RecoveryKind::Instant;
    assert_eq!(choose(&flasks), Some(1));
}
