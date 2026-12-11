use super::*;

#[test]
fn available_skill_uses_distinguish_full_exhausted_and_invalid_cooldowns() {
    assert_eq!(uses_remaining(3, 0), Some(3));
    assert_eq!(uses_remaining(3, 1), Some(2));
    assert_eq!(uses_remaining(3, 3), Some(0));
    assert_eq!(uses_remaining(3, 4), None);
    assert_eq!(uses_remaining(0, 0), None);
    let skills = NamedSkills {
        readiness: BTreeMap::new(),
        uses: BTreeMap::from([
            (
                "flamedash".into(),
                Some(StoredUses {
                    maximum: 3,
                    remaining: 0,
                }),
            ),
            (
                "rallyingcry".into(),
                Some(StoredUses {
                    maximum: 1,
                    remaining: 1,
                }),
            ),
            ("bloodrage".into(), None),
        ]),
    };
    assert_eq!(skills.skills_with_stored_uses(), ["flamedash"]);
    assert_eq!(skills.uses_remaining("FlameDash"), Some(0));
}

#[test]
fn deployment_sources_use_the_low_word_of_the_packed_actor_skill_id() {
    let skill = DeploymentSkill::new("SummonHarbingerOfBrutalityUber".into(), 0xf212_a397, None);
    assert_eq!(skill.source, 0xa397);
}

#[test]
fn molten_shell_is_matched_exactly_not_vaal_variant() {
    assert!(SkillId::MoltenShell.matches_internal_name("MoltenShell"));
    assert!(SkillId::MoltenShell.matches_internal_name("molten_shell_barrier"));
    assert!(!SkillId::MoltenShell.matches_internal_name("VaalMoltenShell"));
    assert!(!SkillId::MoltenShell.matches_internal_name("molten_shell_shield"));
}

#[test]
fn blood_rage_uses_an_exact_name_not_a_similar_skill() {
    assert!(SkillId::BloodRage.matches_internal_name("BloodRage"));
    assert!(SkillId::BloodRage.matches_internal_name("blood_rage"));
    assert!(!SkillId::BloodRage.matches_internal_name("blood_rage_leech"));
}

#[test]
fn new_presets_match_only_their_published_skill_identifiers() {
    for name in ["QuickGuard", "steelskin", "quick_guard"] {
        assert!(SkillId::Steelskin.matches_internal_name(name));
    }
    for name in ["BladefallAltZ", "bladefall_alt_z"] {
        assert!(SkillId::BladefallOfTrarthus.matches_internal_name(name));
    }
    for name in [
        "Bladefall",
        "BladefallAltX",
        "BladefallAltY",
        "BladefallAltMercenary",
        "righteous_blades",
    ] {
        assert!(!SkillId::BladefallOfTrarthus.matches_internal_name(name));
    }
    assert!(!SkillId::Steelskin.matches_internal_name("VaalQuickGuard"));
}

#[test]
fn immortal_call_matches_current_skill_names_and_not_vaal_or_buff_names() {
    for name in ["ImmortalCall", "immortal_call"] {
        assert!(SkillId::ImmortalCall.matches_internal_name(name));
    }
    for name in [
        "VaalImmortalCall",
        "vaal_immortal_call",
        "mortal_call",
        "ImmortalCallTotem",
    ] {
        assert!(!SkillId::ImmortalCall.matches_internal_name(name));
    }
    let wanted = BTreeSet::from([SkillId::ImmortalCall]);
    let found = BTreeMap::from([(SkillId::ImmortalCall, (42, false))]);
    assert_eq!(
        classify(&wanted, &found, &BTreeSet::new(), &HashSet::from([42]))[&SkillId::ImmortalCall],
        SkillReadiness::NotUsable
    );
    assert_eq!(
        classify(&wanted, &found, &BTreeSet::new(), &HashSet::new())[&SkillId::ImmortalCall],
        SkillReadiness::Usable
    );
    assert!(SkillId::ImmortalCall.is_guard());
}

#[test]
fn focus_matches_the_granted_action_without_matching_the_trigger_support() {
    assert!(SkillId::Focus.matches_internal_name("Focus"));
    assert!(SkillId::Focus.matches_internal_name("focus"));
    assert!(!SkillId::Focus.matches_internal_name("SupportTriggerSpellFromHelmet"));
    assert!(!SkillId::Focus.matches_internal_name("ElementalFocus"));
}

#[test]
fn convocation_matches_current_and_legacy_gems_and_respects_cooldown() {
    for name in ["Convocation", "convocation", "ConvocationOld"] {
        assert!(SkillId::Convocation.matches_internal_name(name));
    }
    for name in ["VaalConvocation", "ConvocationTotem", "MinionRecall"] {
        assert!(!SkillId::Convocation.matches_internal_name(name));
    }
    let wanted = BTreeSet::from([SkillId::Convocation]);
    let found = BTreeMap::from([(SkillId::Convocation, (42, false))]);
    let statuses = classify(&wanted, &found, &BTreeSet::new(), &HashSet::from([42]));
    assert_eq!(statuses[&SkillId::Convocation], SkillReadiness::NotUsable);
    let statuses = classify(&wanted, &found, &BTreeSet::new(), &HashSet::new());
    assert_eq!(statuses[&SkillId::Convocation], SkillReadiness::Usable);
}

#[test]
fn offering_skill_matches_only_its_own_internal_name() {
    assert!(SkillId::SpiritOffering.matches_internal_name("SpiritOffering"));
    assert!(SkillId::SpiritOffering.matches_internal_name("spirit_offering"));
    assert!(!SkillId::SpiritOffering.matches_internal_name("FleshOffering"));
    assert!(!SkillId::SpiritOffering.matches_internal_name("VaalSpiritOffering"));
    assert!(SkillId::BoneOffering.matches_internal_name("BoneOffering"));
    assert!(SkillId::BoneOffering.matches_internal_name("bone_offering"));
    assert!(!SkillId::BoneOffering.matches_internal_name("SpiritOffering"));
}

#[test]
fn one_snapshot_classifies_multiple_requested_skills() {
    let requested = BTreeSet::from([SkillId::MoltenShell, SkillId::BloodRage]);
    let found = BTreeMap::from([
        (SkillId::MoltenShell, (3u32, false)),
        (SkillId::BloodRage, (8u32, false)),
    ]);
    let snapshot = classify(&requested, &found, &BTreeSet::new(), &HashSet::from([3u32]));
    assert_eq!(snapshot[&SkillId::MoltenShell], SkillReadiness::NotUsable);
    assert_eq!(snapshot[&SkillId::BloodRage], SkillReadiness::Usable);
    let absent = classify(
        &requested,
        &BTreeMap::new(),
        &BTreeSet::new(),
        &HashSet::new(),
    );
    assert_eq!(absent[&SkillId::MoltenShell], SkillReadiness::NotFound);
    assert_eq!(absent[&SkillId::BloodRage], SkillReadiness::NotFound);
}

#[test]
fn duplicated_skill_fails_closed_without_poisoning_other_requested_skills() {
    let wanted = BTreeSet::from([SkillId::MoltenShell, SkillId::BloodRage]);
    let mut found = BTreeMap::new();
    let mut ambiguous = BTreeSet::new();
    record_match(&mut found, &mut ambiguous, SkillId::MoltenShell, (3, false));
    record_match(&mut found, &mut ambiguous, SkillId::BloodRage, (8, false));
    record_match(&mut found, &mut ambiguous, SkillId::BloodRage, (9, true));

    let statuses = classify(&wanted, &found, &ambiguous, &HashSet::new());
    assert_eq!(statuses[&SkillId::MoltenShell], SkillReadiness::Usable);
    assert_eq!(statuses[&SkillId::BloodRage], SkillReadiness::Ambiguous);
    // Even if cooldown entries use different IDs, ambiguous entries are
    // denied, and the unambiguous skill retains its own cooldown state.
    let cooling = classify(&wanted, &found, &ambiguous, &HashSet::from([3u32]));
    assert_eq!(cooling[&SkillId::MoltenShell], SkillReadiness::NotUsable);
    assert_eq!(cooling[&SkillId::BloodRage], SkillReadiness::Ambiguous);
}

#[test]
fn skill_vectors_are_bounded_and_aligned() {
    assert_eq!(vector_count(0, 0, 16, 128).unwrap(), 0);
    assert_eq!(vector_count(0x10000, 0x10030, 16, 128).unwrap(), 3);
    assert!(vector_count(0x10000, 0x10031, 16, 128).is_err());
    assert!(vector_count(0x10000, 0x20000, 16, 128).is_err());
}
