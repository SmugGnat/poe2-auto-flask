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
