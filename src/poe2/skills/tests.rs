use super::*;

fn skill(name: &str, runtime_id: u32) -> Skill {
    Skill {
        name: name.into(),
        granted_id: None,
        runtime_id,
        address: runtime_id as usize,
        has_cooldown: true,
    }
}

#[test]
fn deployment_sources_preserve_subskills_and_reject_missing_or_ambiguous_skills() {
    let mut skills = Skills {
        entries: vec![
            skill("ArtilleryBallistaPlayer", 0x8506_0040),
            skill("ArtilleryBallistaPlayer", 0x8506_0041),
            skill("ArtilleryBallistaProjectilePlayer", 0x8506_1040),
        ],
        cooldowns: None,
        weapon_set: None,
        visible_slots: BTreeSet::new(),
    };
    assert_eq!(
        skills.deployment_sources("ArtilleryBallista").unwrap(),
        BTreeSet::from([0x8506_0040])
    );
    assert!(skills.deployment_sources("Missing").is_err());
    skills.entries.push(skill("OtherSkillPlayer", 0x8506_0041));
    assert!(skills.deployment_sources("ArtilleryBallista").is_err());
}

#[test]
fn skill_catalog_ids_match_actor_ids_and_ambiguity_blocks_readiness() {
    let mut skills = Skills {
        entries: vec![skill("Fireball", 42)],
        visible_slots: BTreeSet::new(),
        weapon_set: None,
        cooldowns: Some(BTreeMap::from([(
            42,
            Some(Uses {
                maximum: 2,
                remaining: 0,
            }),
        )])),
    };
    assert!(skills.present("fireballplayer"));
    assert_eq!(
        skills.cooldown_readiness("fireballplayer"),
        Some(Readiness::NotUsable)
    );
    assert_eq!(skills.uses_remaining("fireball"), Some(0));
    skills.entries.push(skill("Fireball", 43));
    assert!(skills.present("Fireball"));
    assert_eq!(
        skills.cooldown_readiness("Fireball"),
        Some(Readiness::Ambiguous)
    );
    assert_eq!(skills.uses_remaining("Fireball"), None);
    skills.visible_slots.insert(42);
    assert_eq!(
        skills.cooldown_readiness("Fireball"),
        Some(Readiness::NotUsable)
    );
    skills.visible_slots.insert(43);
    assert_eq!(
        skills.cooldown_readiness("Fireball"),
        Some(Readiness::Ambiguous)
    );
}
#[test]
fn verified_weapon_pair_selects_current_set_even_with_another_set_bound() {
    let first = 0x85010040;
    let second = 0x85010041;
    let mut skills = Skills {
        entries: vec![
            skill("MantraOfDestructionPlayer", first),
            skill("MantraOfDestructionPlayer", second),
        ],
        cooldowns: Some(BTreeMap::new()),
        weapon_set: Some(1),
        visible_slots: BTreeSet::new(),
    };
    skills.visible_slots.insert(skills.entries[0].address);
    assert_eq!(
        skills
            .find("MantraOfDestruction")
            .unwrap()
            .unwrap()
            .runtime_id,
        second
    );
    skills.weapon_set = Some(0);
    assert_eq!(
        skills
            .find("MantraOfDestruction")
            .unwrap()
            .unwrap()
            .runtime_id,
        first
    );
    skills.visible_slots.clear();
    skills
        .entries
        .push(skill("MantraOfDestructionPlayer", 0x86010040));
    assert!(skills.find("MantraOfDestruction").is_err());
}

#[test]
fn stored_use_catalog_lists_both_sets_once_and_uses_the_current_count() {
    let shared_first = 0x85010040;
    let shared_second = 0x85010041;
    let first_only = 0x85020040;
    let second_only = 0x85030041;
    let single_use = 0x85040040;
    let mut skills = Skills {
        entries: vec![
            skill("SharedPlayer", shared_first),
            skill("SharedPlayer", shared_second),
            skill("FirstOnlyPlayer", first_only),
            skill("SecondOnlyPlayer", second_only),
            skill("SingleUsePlayer", single_use),
        ],
        cooldowns: Some(BTreeMap::from([
            (
                shared_first,
                Some(Uses {
                    maximum: 2,
                    remaining: 1,
                }),
            ),
            (
                shared_second,
                Some(Uses {
                    maximum: 3,
                    remaining: 3,
                }),
            ),
            (
                first_only,
                Some(Uses {
                    maximum: 2,
                    remaining: 2,
                }),
            ),
            (
                second_only,
                Some(Uses {
                    maximum: 2,
                    remaining: 2,
                }),
            ),
            (
                single_use,
                Some(Uses {
                    maximum: 1,
                    remaining: 1,
                }),
            ),
        ])),
        weapon_set: Some(0),
        visible_slots: BTreeSet::from([shared_first as usize]),
    };
    let catalog = ["FirstOnlyPlayer", "SecondOnlyPlayer", "SharedPlayer"];
    assert_eq!(skills.stored_use_names(|_| true).unwrap(), catalog);
    assert_eq!(skills.uses_remaining("SharedPlayer"), Some(1));

    skills.weapon_set = Some(1);
    assert_eq!(skills.stored_use_names(|_| true).unwrap(), catalog);
    assert_eq!(skills.uses_remaining("SharedPlayer"), Some(3));
}

#[test]
fn granted_skill_ids_are_listed_and_saved_action_ids_still_resolve() {
    let mut first = skill("RunicFortress", 0x85080040);
    first.granted_id = Some("RefutationPlayer".into());
    let mut second = skill("RunicFortress", 0x85080041);
    second.granted_id = first.granted_id.clone();
    let skills = Skills {
        entries: vec![first, second],
        visible_slots: BTreeSet::new(),
        weapon_set: Some(1),
        cooldowns: Some(BTreeMap::new()),
    };
    assert_eq!(skills.names(), ["RefutationPlayer"]);
    for id in ["RefutationPlayer", "Refutation", "RunicFortress"] {
        assert_eq!(skills.find(id).unwrap().unwrap().runtime_id, 0x85080041);
        assert_eq!(skills.source_matches(0x85080040, id), Some(true));
        assert!(skills.matches_slot(id, 0x85080040));
    }
}

#[test]
fn a_skill_granted_by_the_other_weapon_set_can_remain_bound() {
    let skill_id = 0x80410041;
    let shred = Skill {
        has_cooldown: false,
        ..skill("WolfShredPlayer", skill_id)
    };
    let skills = Skills {
        visible_slots: BTreeSet::from([shred.address]),
        entries: vec![shred],
        cooldowns: Some(BTreeMap::new()),
        weapon_set: Some(0),
    };
    assert!(skills.present("WolfShred"));
    assert_eq!(
        skills.find("WolfShred").unwrap().unwrap().runtime_id,
        skill_id
    );
    assert_eq!(
        skills.cooldown_readiness("WolfShred"),
        Some(Readiness::Usable)
    );
}

#[test]
fn invalid_cooldown_entries_do_not_hide_other_skill_states() {
    let mut valid = [0u8; COOLDOWN_STRIDE];
    valid[COOLDOWN_MAX..COOLDOWN_MAX + 4].copy_from_slice(&2_u32.to_le_bytes());
    valid[COOLDOWN_RUNTIME_ID..COOLDOWN_RUNTIME_ID + 4].copy_from_slice(&42_u32.to_le_bytes());
    let mut invalid = [0u8; COOLDOWN_STRIDE];
    invalid[COOLDOWN_RUNTIME_ID..COOLDOWN_RUNTIME_ID + 4].copy_from_slice(&43_u32.to_le_bytes());
    let reading = decode_cooldowns(&[valid, invalid].concat());
    assert_eq!(reading[&42].unwrap().remaining, 2);
    assert_eq!(reading[&43], None);
}

#[test]
fn three_weapon_set_variants_use_the_current_count_and_match_bound_variants() {
    let ids = [0x8604_0040, 0x8604_0041, 0x8604_0042];
    let mut skills = Skills {
        entries: ids.map(|id| skill("SharedPlayer", id)).into(),
        cooldowns: Some(
            ids.into_iter()
                .zip([1, 2, 0])
                .map(|(id, remaining)| {
                    (
                        id,
                        Some(Uses {
                            maximum: 3,
                            remaining,
                        }),
                    )
                })
                .collect(),
        ),
        weapon_set: Some(2),
        visible_slots: BTreeSet::from([ids[1] as usize]),
    };
    for (set, remaining) in [1, 2, 0].into_iter().enumerate() {
        skills.weapon_set = Some(set as u32);
        assert_eq!(skills.find("Shared").unwrap().unwrap().runtime_id, ids[set]);
        assert_eq!(skills.uses_remaining("Shared"), Some(remaining));
        assert_eq!(
            skills.cooldown_readiness("Shared"),
            Some(if remaining == 0 {
                Readiness::NotUsable
            } else {
                Readiness::Usable
            })
        );
        assert_eq!(skills.stored_use_names(|_| true).unwrap(), ["SharedPlayer"]);
        for id in ids {
            assert!(skills.matches_slot("Shared", id as usize));
        }
    }
    skills.entries.push(skill("SharedPlayer", 0x8704_0042));
    skills.visible_slots.clear();
    assert!(
        skills.find("Shared").is_err(),
        "separate grants must remain ambiguous"
    );
}

#[test]
fn deployment_scope_unifies_three_weapon_sets_and_preserves_subskills() {
    let mut skills = Skills {
        entries: vec![
            skill("SummonPlayer", 0x8604_0040),
            skill("SummonPlayer", 0x8604_0041),
            skill("SummonPlayer", 0x8604_0042),
            skill("SummonAttackPlayer", 0x8604_1042),
        ],
        cooldowns: None,
        weapon_set: Some(2),
        visible_slots: BTreeSet::new(),
    };
    assert_eq!(
        skills.deployment_sources("Summon").unwrap(),
        BTreeSet::from([0x8604_0040])
    );
    assert_eq!(
        skills.deployment_sources("SummonAttack").unwrap(),
        BTreeSet::from([0x8604_1040])
    );
    skills.entries.push(skill("OtherPlayer", 0x8604_0042));
    assert!(skills.deployment_sources("Summon").is_err());
}

#[test]
fn third_set_picker_needs_a_live_selector_or_a_third_set_grant() {
    let mut skills = Skills {
        entries: vec![
            skill("Shared", 0x8604_0040),
            skill("Shared", 0x8604_0041),
            skill("Other", 0x8604_0043),
        ],
        cooldowns: None,
        weapon_set: Some(0),
        visible_slots: BTreeSet::new(),
    };
    assert!(!skills.third_weapon_set_confirmed());
    skills.weapon_set = Some(2);
    assert!(skills.third_weapon_set_confirmed());
    skills.entries.push(skill("Shared", 0x8604_0042));
    for active in [0, 1] {
        skills.weapon_set = Some(active);
        assert!(skills.third_weapon_set_confirmed());
    }
    skills.weapon_set = None;
    assert!(!skills.third_weapon_set_confirmed());
}

#[test]
fn third_set_selector_is_known_and_unsupported_encodings_remain_unavailable() {
    for index in 0..3 {
        assert_eq!(decode_weapon_set(index), Some(index as u32));
        assert_eq!(
            runtime_weapon_set(0x8604_0040 + index as u32),
            Some(index as u32)
        );
    }
    for index in [-1, 3, i32::MIN, i32::MAX] {
        assert_eq!(decode_weapon_set(index), None);
    }
    for id in [0x8604_0002, 0x8604_0043, 0x8604_00C3] {
        assert_eq!(runtime_weapon_set(id), None);
        assert_eq!(deployment_source(id), id);
    }
}

#[test]
fn a_missing_current_variant_uses_only_a_unique_bound_variant() {
    let first = 0x8604_0040;
    let second = 0x8604_0041;
    let mut skills = Skills {
        entries: vec![skill("SharedPlayer", first), skill("SharedPlayer", second)],
        cooldowns: None,
        weapon_set: Some(2),
        visible_slots: BTreeSet::new(),
    };
    assert!(skills.find("Shared").is_err());
    skills.visible_slots.insert(second as usize);
    assert_eq!(skills.find("Shared").unwrap().unwrap().runtime_id, second);
    skills.visible_slots.insert(first as usize);
    assert!(skills.find("Shared").is_err());
}

#[test]
fn weapon_set_selection_preserves_other_source_flags() {
    let ids = [0x8604_00C0, 0x8604_00C1, 0x8604_00C2];
    let mut skills = Skills {
        entries: ids.map(|id| skill("SharedPlayer", id)).into(),
        cooldowns: None,
        weapon_set: Some(2),
        visible_slots: BTreeSet::new(),
    };
    for (set, id) in ids.into_iter().enumerate() {
        skills.weapon_set = Some(set as u32);
        assert_eq!(skills.find("Shared").unwrap().unwrap().runtime_id, id);
        assert_eq!(deployment_source(id), ids[0]);
        assert!(skills.matches_slot("Shared", ids[2] as usize));
    }
    assert!(!same_weapon_set_variant(
        &skills.entries[0],
        &skill("SharedPlayer", 0x8604_0041)
    ));
}
