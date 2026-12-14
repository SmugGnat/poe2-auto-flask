use super::*;
#[test]
fn only_single_events_latch_and_skill_aliases_are_game_specific() {
    assert!(is_trigger(InputMode::Pressed, 0));
    assert!(is_trigger(InputMode::Released, 0));
    assert!(!is_trigger(InputMode::Pressed, 500));
    assert!(!is_trigger(InputMode::Held, 500));
    assert!(same_skill(Game::Poe2, "Cyclone", "CyclonePlayer"));
    assert!(!same_skill(Game::Poe1, "Cyclone", "CyclonePlayer"));
}
#[test]
fn resource_conditions_keep_rechecking_but_own_readiness_and_trigger_edges_do_not_end_the_cast() {
    let mut branch = Branch::default();
    branch.action.skill = "CyclonePlayer".into();
    branch.groups[0].conditions = vec![
        Condition {
            field: Field::SkillReady,
            id: "Cyclone".into(),
            evaluator: crate::rules::Evaluator::Equal,
            value: 1,
            ..Default::default()
        },
        Condition {
            field: Field::BuffStacks,
            id: "stacks".into(),
            evaluator: crate::rules::Evaluator::Less,
            value: 20,
            ..Default::default()
        },
        Condition {
            field: Field::Input,
            evaluator: crate::rules::Evaluator::Equal,
            value: 1,
            ..Default::default()
        },
    ];
    let read = |value| {
        move |condition: &Condition| match condition.field {
            Field::SkillReady => panic!("own readiness is a start-only check"),
            Field::Input => Some(0.0),
            _ => value,
        }
    };
    assert_eq!(
        continued_match(Game::Poe2, &branch, &[(0, 2)], read(Some(19.0))),
        Match::Yes
    );
    assert_eq!(
        continued_match(Game::Poe2, &branch, &[(0, 2)], read(Some(20.0))),
        Match::No
    );
    assert_eq!(
        continued_match(Game::Poe2, &branch, &[(0, 2)], read(None)),
        Match::Unavailable
    );
    assert_eq!(
        continued_match(Game::Poe2, &branch, &[], read(Some(19.0))),
        Match::No
    );
    branch.groups[0].conditions[0].id = "OtherSkill".into();
    assert_eq!(
        continued_match(Game::Poe2, &branch, &[(0, 2)], |condition| {
            if condition.field == Field::SkillReady {
                Some(0.0)
            } else {
                Some(19.0)
            }
        }),
        Match::No
    );
}

fn held_runtime() -> (RuleRuntime, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut runtime = RuleRuntime::default();
    runtime
        .load(
            &RuleSettings {
                enabled: true,
                rules: vec![crate::rules::Rule::new(1)],
            },
            false,
        )
        .unwrap();
    let mut branch = Branch::default();
    branch.action.hold = true;
    let area = AreaInfo {
        id: "test".into(),
        name: "test".into(),
        act: 1,
        is_town: false,
        is_hideout: false,
        world_data_offset: 0,
        world_data: 0,
        area_row: 0,
    };
    runtime.channel = Some(Channel::new(
        1,
        branch,
        KeyBinding::parse_input("Q").unwrap(),
        area,
        None,
        HeldInput::test_guard(std::sync::Arc::clone(&count)),
        None,
    ));
    (runtime, count)
}

#[test]
fn safety_resets_profile_changes_config_changes_and_drop_release_exactly_once() {
    use std::sync::atomic::Ordering;
    for operation in 0..4 {
        let (mut runtime, count) = held_runtime();
        assert!(runtime.holding());
        match operation {
            0 => runtime.reset_conditions(),
            1 => {
                let settings = runtime.settings.clone();
                runtime.load(&settings, true).unwrap();
            }
            2 => runtime.load(&RuleSettings::default(), false).unwrap(),
            _ => runtime.stop_channel(),
        }
        assert!(!runtime.holding());
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert!(runtime.last_dispatch.contains_key(&1) || operation == 1 || operation == 2);
        runtime.stop_channel();
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }
    let (runtime, count) = held_runtime();
    drop(runtime);
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[test]
fn poe2_idle_channel_allows_stationary_casting_and_releases_when_position_changes() {
    let gate = MovementGate {
        enabled: true,
        mode: MovementMode::NotMoving,
        min_run_ms: 0,
    };
    let casting = Some(MovementSample {
        state: MovementState::Other,
        running_for: None,
    });
    let position = Some([120.0, 140.0]);
    assert_eq!(
        continued_movement(Game::Poe2, gate, casting, position, position),
        Match::Yes
    );
    assert_eq!(
        continued_movement(Game::Poe2, gate, casting, position, Some([121.0, 140.0])),
        Match::No
    );
    assert_eq!(
        continued_movement(Game::Poe2, gate, casting, None, position),
        Match::Unavailable
    );
    assert_eq!(
        continued_movement(Game::Poe2, gate, casting, position, None),
        Match::Unavailable
    );
    assert_eq!(
        continued_movement(Game::Poe2, gate, None, position, position),
        Match::Unavailable
    );
    assert_eq!(
        continued_movement(Game::Poe2, gate, casting, position, Some([f32::NAN, 140.0])),
        Match::Unavailable
    );
    let running = Some(MovementSample {
        state: MovementState::Running,
        running_for: None,
    });
    assert_eq!(
        continued_movement(Game::Poe2, gate, running, position, position),
        Match::No
    );
    assert_eq!(
        continued_movement(Game::Poe2, MovementGate::default(), None, None, None),
        Match::Yes
    );
    // PoE1 retains its existing Not Running semantics and does not read position.
    let poe1 = Some(MovementSample {
        state: MovementState::NotRunning,
        running_for: None,
    });
    assert_eq!(
        continued_movement(Game::Poe1, gate, poe1, None, None),
        Match::Yes
    );
    assert_eq!(
        continued_movement(Game::Poe1, gate, casting, position, position),
        Match::No
    );
}

#[test]
fn moving_poe2_channel_keeps_its_satisfied_start_duration_during_cast_animation() {
    let gate = MovementGate {
        enabled: true,
        mode: MovementMode::Moving,
        min_run_ms: 500,
    };
    let casting = Some(MovementSample {
        state: MovementState::Other,
        running_for: None,
    });
    assert_eq!(movement_matches(gate, casting), Match::No);
    assert_eq!(
        continued_movement(
            Game::Poe2,
            gate,
            casting,
            Some([10.0, 20.0]),
            Some([11.0, 20.0])
        ),
        Match::Yes
    );
    assert_eq!(
        continued_movement(
            Game::Poe2,
            gate,
            casting,
            Some([10.0, 20.0]),
            Some([10.0, 20.0])
        ),
        Match::No
    );
}
