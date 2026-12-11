use super::*;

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
    assert!(!Field::ExertedAttacks.supports(Game::Poe2));
}
