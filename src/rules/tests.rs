use super::*;

#[test]
fn input_conditions_and_actions_persist_for_both_games() {
    use crate::input::condition::{InputCondition, InputMode};
    let mut rule = Rule::new(1);
    rule.enabled = true;
    let branch = &mut rule.branches[0];
    branch.action.input = true;
    branch.action.skill.clear();
    branch.action.key = "Shift+Mouse 5".into();
    branch.groups[0].conditions = vec![Condition {
        field: Field::Input,
        evaluator: Evaluator::Equal,
        value: 1,
        input: Some(InputCondition {
            key: "Mouse 4".into(),
            mode: InputMode::Pressed,
            duration_ms: 500,
        }),
        ..Condition::default()
    }];
    let mut settings = RuleSettings {
        enabled: true,
        rules: vec![rule],
    };
    for game in [Game::Poe1, Game::Poe2] {
        settings
            .validate(game, Some(AutomationKey::default()), &[])
            .unwrap();
        let encoded = toml::to_string(&settings).unwrap();
        assert_eq!(toml::from_str::<RuleSettings>(&encoded).unwrap(), settings);
    }
    let binding = settings.rules[0].branches[0]
        .action
        .binding()
        .unwrap()
        .unwrap();
    assert_eq!(binding.label(), "Shift+Mouse 5");
    // Observed keys are not reserved output keys.
    let observed = KeyBinding::parse_input("Mouse 4").unwrap();
    settings.validate(Game::Poe1, None, &[observed]).unwrap();
    assert!(settings.validate(Game::Poe1, None, &[binding]).is_err());
    settings.rules[0].branches[0].action.flask_slot = Some(1);
    assert!(settings.validate(Game::Poe1, None, &[]).is_err());
}

#[test]
fn invalid_input_keys_durations_and_negative_states_are_rejected() {
    use crate::input::condition::{InputCondition, InputMode};
    let mut check = Condition {
        field: Field::Input,
        evaluator: Evaluator::Equal,
        value: 1,
        input: Some(InputCondition {
            key: "Q".into(),
            mode: InputMode::Pressed,
            duration_ms: 0,
        }),
        ..Condition::default()
    };
    check.validate().unwrap();
    assert_eq!(check.matches(None), Match::Unavailable);
    assert_eq!(check.matches(Some(0.0)), Match::No);
    check.input.as_mut().unwrap().duration_ms = u32::MAX;
    assert_eq!(check.validate().unwrap_err().0, RuleField::InputDuration);
    check.input.as_mut().unwrap().duration_ms = 0;
    check.input.as_mut().unwrap().key = "bad key".into();
    assert_eq!(check.validate().unwrap_err().0, RuleField::Input);
    check.input.as_mut().unwrap().key = "Q".into();
    check.evaluator = Evaluator::NotEqual;
    assert_eq!(check.validate().unwrap_err().0, RuleField::Evaluator);
    let old_action = "skill = 'BloodRage'\nkey = 'Q'\ninterval_ms = 1000";
    assert!(!toml::from_str::<RuleAction>(old_action).unwrap().input);
    assert!(!toml::to_string(&RuleAction::default())
        .unwrap()
        .contains("input"));
}

fn condition(field: Field, evaluator: Evaluator, value: u32) -> Condition {
    Condition {
        field,
        evaluator,
        value,
        ..Default::default()
    }
}

#[test]
fn monster_power_is_poe2_only_persists_and_fails_closed_when_unavailable() {
    let check = Condition {
        field: Field::SkillMonsterPower,
        id: "InfernalCryPlayer".into(),
        evaluator: Evaluator::AtLeast,
        value: 7,
        ..Condition::default()
    };
    assert!(check.field.supports(Game::Poe2));
    assert!(!check.field.supports(Game::Poe1));
    assert!(check.field.uses_id());
    assert!(check.field.is_skill());
    let encoded = toml::to_string(&check).unwrap();
    assert!(encoded.contains("skill_monster_power"));
    assert_eq!(toml::from_str::<Condition>(&encoded).unwrap(), check);
    let branch = Branch {
        groups: vec![Group {
            conditions: vec![check],
            ..Group::default()
        }],
        ..Branch::default()
    };
    assert_eq!(branch.evaluate(|_| Some(7.5)), Match::Yes);
    assert_eq!(branch.evaluate(|_| Some(6.0)), Match::No);
    assert_eq!(branch.evaluate(|_| None), Match::Unavailable);
}

#[test]
fn numerical_evaluators_handle_strict_and_inclusive_boundaries() {
    let expected = [
        [false, true, false],
        [true, false, true],
        [false, false, true],
        [false, true, true],
        [true, false, false],
        [true, true, false],
    ];
    for (evaluator, outcomes) in Evaluator::ALL.into_iter().zip(expected) {
        assert_eq!(
            [79.9, 80.0, 80.1].map(|value| evaluator.test(value, 80.0)),
            outcomes
        );
    }
}

#[test]
fn missing_facts_cannot_satisfy_negation_or_required_groups() {
    let mut branch = Branch {
        groups: vec![
            Group {
                mode: MatchMode::Any,
                conditions: vec![
                    condition(Field::LifePercent, Evaluator::AtLeast, 80),
                    condition(Field::ShieldPercent, Evaluator::Less, 40),
                ],
            },
            Group {
                mode: MatchMode::All,
                conditions: vec![condition(Field::PlayerBuff, Evaluator::NotEqual, 1)],
            },
        ],
        ..Default::default()
    };
    let no_buff_sample = |check: &Condition| match check.field {
        Field::LifePercent => Some(90.0),
        _ => None,
    };
    assert_eq!(branch.evaluate(no_buff_sample), Match::Unavailable);
    assert_eq!(
        branch.evaluate(|c| if c.field == Field::PlayerBuff {
            Some(0.0)
        } else {
            no_buff_sample(c)
        }),
        Match::Yes
    );
    branch.mode = MatchMode::Any;
    assert_eq!(branch.evaluate(no_buff_sample), Match::Yes);
    assert_eq!(branch.evaluate(|_| None), Match::Unavailable);
}

#[test]
fn enabled_rules_reject_normalized_key_collisions() {
    let mut first = Rule::new(1);
    first.enabled = true;
    let mut second = Rule::new(2);
    second.enabled = true;
    second.branches[0].action.key = "ctrl+t".into();
    let mut data = RuleSettings {
        enabled: true,
        rules: vec![first, second],
    };
    assert!(data
        .validate(Game::Poe1, None, &[])
        .unwrap_err()
        .to_string()
        .contains("already used by"));
    data.enabled = false;
    data.validate(Game::Poe1, None, &[]).unwrap();
    data.enabled = true;
    data.rules[1].enabled = false;
    data.validate(Game::Poe1, None, &[]).unwrap();
    let key = data.rules[0].branches[0].action.binding().unwrap().unwrap();
    assert!(data
        .validate(Game::Poe1, None, &[key])
        .unwrap_err()
        .to_string()
        .contains("preset"));
    data.rules[0].branches[0].action.key = AutomationKey::default().label();
    assert!(data
        .validate(Game::Poe1, Some(AutomationKey::default()), &[])
        .unwrap_err()
        .to_string()
        .contains("shortcut"));
}

#[test]
fn game_neutral_toml_round_trips_nested_branches() {
    let mut rule = Rule::new(4);
    rule.branches.push(Branch::default());
    rule.branches[1].groups.push(Group {
        mode: MatchMode::All,
        conditions: vec![Condition {
            field: Field::NearbyEnemies,
            value: 3,
            radius: 100,
            rarity: 2,
            ..Default::default()
        }],
    });
    let settings = RuleSettings {
        enabled: true,
        rules: vec![rule],
    };
    let encoded = toml::to_string(&settings).unwrap();
    let decoded: RuleSettings = toml::from_str(&encoded).unwrap();
    assert_eq!(settings, decoded);
    for game in [Game::Poe1, Game::Poe2] {
        assert!(Field::ManaPercent.supports(game));
        assert!(Field::BuffSeconds.supports(game));
    }
    assert!(Field::NearbyEnemies.supports(Game::Poe1));
    assert!(Field::NearbyEnemies.supports(Game::Poe2));
    assert!(Field::Rage.supports(Game::Poe2));
    assert!(!Field::Rage.supports(Game::Poe1));
    assert!(Field::Darkness.supports(Game::Poe2));
    assert!(!Field::Darkness.supports(Game::Poe1));
    assert!(Field::WeaponSet.supports(Game::Poe2));
    assert!(!Field::WeaponSet.supports(Game::Poe1));
    assert!(!Field::ExertedAttacks.supports(Game::Poe2));
}

#[test]
fn weapon_set_condition_accepts_one_through_three_and_rejects_zero_and_four() {
    let mut check = Condition {
        field: Field::WeaponSet,
        evaluator: Evaluator::Equal,
        ..Condition::default()
    };
    for value in 1..=3 {
        check.value = value;
        assert!(check.validate().is_ok());
    }
    for value in [0, 4] {
        check.value = value;
        assert_eq!(check.validate().unwrap_err().0, RuleField::Value);
    }
    check.value = 2;
    for evaluator in Evaluator::ALL {
        check.evaluator = evaluator;
        check.validate().unwrap();
        assert_eq!(check.matches(None), Match::Unavailable);
        for set in [1.0, 2.0, 3.0] {
            assert_eq!(
                check.matches(Some(set)) == Match::Yes,
                evaluator.test(set, 2.0)
            );
        }
    }
}

#[test]
fn recent_hit_is_a_poe2_boolean_and_needs_a_reading_for_both_answers() {
    let mut check = Condition {
        field: Field::HitEnemyRecently,
        evaluator: Evaluator::Equal,
        value: 1,
        ..Condition::default()
    };
    assert!(check.field.supports(Game::Poe2));
    assert!(!check.field.supports(Game::Poe1));
    assert!(!check.field.is_buff());
    check.validate().unwrap();
    assert_eq!(check.matches(Some(1.0)), Match::Yes);
    assert_eq!(check.matches(Some(0.0)), Match::No);
    assert_eq!(check.matches(None), Match::Unavailable);
    check.evaluator = Evaluator::NotEqual;
    check.validate().unwrap();
    assert_eq!(check.matches(Some(1.0)), Match::No);
    assert_eq!(check.matches(Some(0.0)), Match::Yes);
    assert_eq!(check.matches(None), Match::Unavailable);
    let text = toml::to_string(&check).unwrap();
    assert!(text.contains("field = \"hit_enemy_recently\""));
    assert_eq!(toml::from_str::<Condition>(&text).unwrap(), check);
    check.value = 2;
    assert_eq!(check.validate().unwrap_err().0, RuleField::Value);
    check.value = 1;
    check.evaluator = Evaluator::AtLeast;
    assert_eq!(check.validate().unwrap_err().0, RuleField::Evaluator);
}

#[test]
fn darkness_conditions_round_trip_and_fail_closed_when_unavailable() {
    let condition = Condition {
        field: Field::Darkness,
        evaluator: Evaluator::AtLeast,
        value: 10,
        ..Condition::default()
    };
    let text = toml::to_string(&condition).unwrap();
    assert!(text.contains("field = \"darkness\""));
    let decoded: Condition = toml::from_str(&text).unwrap();
    assert_eq!(decoded, condition);
    assert_eq!(decoded.matches(Some(10.0)), Match::Yes);
    assert_eq!(decoded.matches(Some(9.0)), Match::No);
    assert_eq!(decoded.matches(None), Match::Unavailable);
    let absent = Condition {
        evaluator: Evaluator::Equal,
        value: 0,
        ..condition
    };
    assert_eq!(absent.matches(Some(0.0)), Match::Yes);
    assert_eq!(absent.matches(None), Match::Unavailable);
}

#[test]
fn hold_is_opt_in_and_only_valid_on_skill_actions() {
    for game in [Game::Poe1, Game::Poe2] {
        let action = RuleAction::default();
        let serialized = toml::to_string(&action).unwrap();
        assert!(!serialized.contains("hold"));
        let mut old: RuleAction = toml::from_str(&serialized).unwrap();
        assert!(!old.hold);
        old.hold = true;
        assert!(old.validate(game).is_ok());
        assert!(
            toml::from_str::<RuleAction>(&toml::to_string(&old).unwrap())
                .unwrap()
                .hold
        );
        old.input = true;
        assert!(old.validate(game).is_err());
        old.input = false;
        old.flask_slot = Some(1);
        assert!(old.validate(game).is_err());
    }
}

#[test]
fn enemy_buff_filters_round_trip_and_leave_old_conditions_unchanged() {
    let legacy =
        "field = 'nearby_enemies'\nevaluator = 'at_least'\nvalue = 1\nradius = 60\nrarity = 2";
    let mut condition: Condition = toml::from_str(legacy).unwrap();
    assert!(condition.enemy_buff.is_default());
    assert!(!toml::to_string(&condition).unwrap().contains("enemy_buff"));
    condition.enemy_buff.enabled = true;
    assert_eq!(condition.validate().unwrap_err().0, RuleField::EnemyBuff);
    condition.enemy_buff.id = "blinded".into();
    condition.validate().unwrap();
    for present in [true, false] {
        condition.enemy_buff.present = present;
        let encoded = toml::to_string(&condition).unwrap();
        assert_eq!(toml::from_str::<Condition>(&encoded).unwrap(), condition);
        for evaluator in Evaluator::ALL {
            condition.evaluator = evaluator;
            assert_eq!(condition.matches(None), Match::Unavailable);
        }
    }
    condition.enemy_buff.id = "not an id".into();
    assert!(condition.validate().is_err());
    condition.enemy_buff.enabled = false;
    condition.validate().unwrap();
    condition.enemy_buff.id = "blinded".into();
    condition.enemy_buff.enabled = true;
    condition.field = Field::NearbyCorpses;
    assert_eq!(condition.validate().unwrap_err().0, RuleField::EnemyBuff);
    condition.field = Field::NearbyEnemies;
    let mut rule = Rule::new(1);
    rule.branches[0].groups[0].conditions = vec![condition];
    for game in [Game::Poe1, Game::Poe2] {
        rule.validate(game).unwrap();
    }
}

#[test]
fn owned_entity_distance_counts_only_the_matching_positions() {
    let mut filter = DistanceFilter {
        enabled: true,
        evaluator: Evaluator::AtMost,
    };
    let positions = [10.0_f32.powi(2), 75.0_f32.powi(2), 100.0_f32.powi(2)];
    assert_eq!(filter.count(&positions, 75), Some(2));
    assert_eq!(filter.count(&[100.0_f32.powi(2); 3], 75), Some(0));
    assert_eq!(filter.count(&[10.0_f32.powi(2); 3], 75), Some(3));
    assert_eq!(filter.count(&[], 75), Some(0));
    for (operator, expected) in [
        (Evaluator::Equal, 1),
        (Evaluator::NotEqual, 2),
        (Evaluator::Greater, 1),
        (Evaluator::AtLeast, 2),
        (Evaluator::Less, 1),
        (Evaluator::AtMost, 2),
    ] {
        filter.evaluator = operator;
        assert_eq!(filter.count(&positions, 75), Some(expected));
    }
    filter.evaluator = Evaluator::AtMost;
    assert_eq!(filter.count(&[0.0, 1.0], 0), Some(1));
    for invalid in [f32::NAN, f32::INFINITY, -1.0] {
        assert_eq!(filter.count(&[invalid], 75), None);
    }
    filter.enabled = false;
    assert_eq!(filter.count(&positions, 75), Some(3));
}

#[test]
fn owned_distance_settings_persist_without_changing_legacy_count_rules() {
    let old = r#"
field = 'owned_entity_count'
evaluator = 'less'
value = 3
entity_skill = 'ArtilleryBallistaPlayer'
"#;
    let mut condition: Condition = toml::from_str(old).unwrap();
    assert!(!condition.distance.enabled);
    assert_eq!(condition.radius, 60);
    assert!(!toml::to_string(&condition).unwrap().contains("distance"));
    condition.distance.enabled = true;
    condition.radius = 75;
    condition.validate().unwrap();
    assert_eq!(
        condition.matches(
            condition
                .distance
                .count(&[100.0_f32.powi(2); 3], 75)
                .map(|n| n as f64)
        ),
        Match::Yes
    );
    assert_eq!(
        condition.matches(
            condition
                .distance
                .count(&[10.0_f32.powi(2); 3], 75)
                .map(|n| n as f64)
        ),
        Match::No
    );
    assert_eq!(condition.matches(None), Match::Unavailable);
    condition.distance.evaluator = Evaluator::Greater;
    condition.distance.enabled = false;
    let raw = toml::to_string(&condition).unwrap();
    assert_eq!(toml::from_str::<Condition>(&raw).unwrap(), condition);
    condition.distance.enabled = true;
    condition.radius = 151;
    assert_eq!(condition.validate().unwrap_err().0, RuleField::Radius);
    condition.radius = 0;
    condition.validate().unwrap();
    condition.field = Field::OwnedEntityBuff;
    assert_eq!(condition.validate().unwrap_err().0, RuleField::Radius);
}
