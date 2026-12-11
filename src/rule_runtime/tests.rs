use crate::poe1::buffs::EffectCounter;
use crate::poe1::flasks::FlaskSlot;
use crate::poe1::recovery::RecoveryKind;

use super::*;

#[test]
fn movement_gate_allows_normal_sprint_stops_as_idle() {
    let now = Instant::now();
    let mut runtime = RuleRuntime::default();
    let gate = MovementGate {
        enabled: true,
        min_run_ms: 200,
        ..MovementGate::default()
    };
    let idle = MovementGate {
        mode: MovementMode::NotMoving,
        ..gate
    };
    assert_eq!(movement_matches(MovementGate::default(), None), Match::Yes);
    assert_eq!(movement_matches(idle, None), Match::Unavailable);
    runtime.sample_movement_state(Some(MovementState::Running), now);
    assert_eq!(movement_matches(gate, runtime.movement), Match::No);
    assert_eq!(movement_matches(idle, runtime.movement), Match::No);
    runtime.sample_movement_state(
        Some(MovementState::Running),
        now + Duration::from_millis(200),
    );
    assert_eq!(movement_matches(gate, runtime.movement), Match::Yes);
    runtime.sample_movement_state(Some(MovementState::Other), now + Duration::from_millis(300));
    assert_eq!(movement_matches(idle, runtime.movement), Match::No);
    runtime.sample_movement_state(
        Some(MovementState::Running),
        now + Duration::from_millis(400),
    );
    assert_eq!(movement_matches(gate, runtime.movement), Match::No);
    runtime.sample_movement_state(Some(MovementState::Idle), now + Duration::from_millis(500));
    assert_eq!(movement_matches(idle, runtime.movement), Match::Yes);
    assert_eq!(movement_matches(gate, runtime.movement), Match::No);
    runtime.sample_movement_state(
        Some(MovementState::SprintEnding),
        now + Duration::from_millis(600),
    );
    assert_eq!(movement_matches(idle, runtime.movement), Match::Yes);
    assert_eq!(movement_matches(gate, runtime.movement), Match::No);
    runtime.reset_movement();
    assert_eq!(movement_matches(gate, runtime.movement), Match::Unavailable);

    runtime.sample_movement(Some(1), now);
    assert_eq!(movement_matches(idle, runtime.movement), Match::Yes);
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
