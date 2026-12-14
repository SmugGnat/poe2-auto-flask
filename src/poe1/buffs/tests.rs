use super::*;

#[test]
fn fortification_requires_a_verified_total_when_effects_are_active() {
    let mut stats = BTreeMap::new();
    assert_eq!(fortification_count(&stats, false, false), Some(0));
    assert_eq!(fortification_count(&stats, true, false), None);

    stats.insert(FORTIFICATION_UNCAPPED, 25);
    stats.insert(0x3AA7, 20);
    assert_eq!(fortification_count(&stats, true, false), None);
    stats.insert(FORTIFICATION_MAXIMUM, 23);
    assert_eq!(fortification_count(&stats, true, false), Some(23));

    stats.insert(FORTIFICATION_CURRENT, 20);
    assert_eq!(fortification_count(&stats, true, false), Some(20));
    assert_eq!(fortification_count(&stats, true, true), None);
}

#[test]
fn flask_effect_requires_player_and_valid_slot() {
    assert_eq!(flask_slot(4, 18, 18, 4, 3.0, 5.0), Some(4));
    assert_eq!(flask_slot(4, 19, 18, 4, 3.0, 5.0), None);
    assert_eq!(flask_slot(3, 18, 18, 4, 3.0, 5.0), None);
    assert_eq!(flask_slot(4, 18, 18, 5, 3.0, 5.0), None);
    assert_eq!(flask_slot(4, 18, 18, -1, 3.0, 5.0), None);
    assert_eq!(flask_slot(4, 18, 18, 4, f32::NAN, 5.0), None);
    assert_eq!(flask_slot(4, 18, 18, 4, 6.0, 5.0), None);
}

#[test]
fn effect_vector_is_bounded() {
    assert_eq!(effect_count(0, 0).unwrap(), 0);
    assert_eq!(effect_count(0x10000, 0x10028).unwrap(), 5);
    assert!(effect_count(0x10000, 0x11008).is_err());
    assert!(effect_count(0x10000, 0x10009).is_err());
}

#[test]
fn minion_offering_checks_the_exact_definition_and_current_membership() {
    let process = Process::current_for_tests().unwrap();
    let mut name = [0u16; MAX_NAME_UNITS];
    for (unit, value) in name.iter_mut().zip(BONE_OFFERING_BUFF.encode_utf16()) {
        *unit = value;
    }
    let mut definition = [0; DEFINITION_BUFF_TYPE + 1];
    definition[..8].copy_from_slice(&(name.as_ptr() as u64).to_le_bytes());
    let mut effect = [0; STATUS_DEFINITION + 8];
    effect[STATUS_DEFINITION..].copy_from_slice(&(definition.as_ptr() as u64).to_le_bytes());
    let pointers = [effect.as_ptr() as u64];
    let first = pointers.as_ptr() as u64;
    let mut component = [0; BUFFS_EFFECTS + 16];
    component[BUFFS_EFFECTS..][..8].copy_from_slice(&first.to_le_bytes());
    component[BUFFS_EFFECTS + 8..].copy_from_slice(&(first + 8).to_le_bytes());

    let mut cache = BoneOfferingEffects::default();
    let mut remaining = 3;
    assert!(cache
        .contains(&process, component.as_ptr() as usize, &mut remaining)
        .unwrap());
    component[BUFFS_EFFECTS + 8..].copy_from_slice(&first.to_le_bytes());
    assert!(!cache
        .contains(&process, component.as_ptr() as usize, &mut remaining)
        .unwrap());

    // A different definition with the same prefix cannot block Bone Offering.
    let mut similar_name = name;
    similar_name[BONE_OFFERING_BUFF.len()] = u16::from(b'x');
    let mut other_definition = definition;
    other_definition[..8].copy_from_slice(&(similar_name.as_ptr() as u64).to_le_bytes());
    effect[STATUS_DEFINITION..].copy_from_slice(&(other_definition.as_ptr() as u64).to_le_bytes());
    component[BUFFS_EFFECTS + 8..].copy_from_slice(&(first + 8).to_le_bytes());
    assert!(!cache
        .contains(&process, component.as_ptr() as usize, &mut remaining)
        .unwrap());
}

#[test]
fn deployed_buff_catalog_collects_actual_ids_within_its_read_budget() {
    let process = Process::current_for_tests().unwrap();
    let mut name = [0u16; MAX_NAME_UNITS];
    for (unit, value) in name.iter_mut().zip("Another_Effect".encode_utf16()) {
        *unit = value;
    }
    let mut definition = [0; DEFINITION_BUFF_TYPE + 1];
    definition[..8].copy_from_slice(&(name.as_ptr() as u64).to_le_bytes());
    let mut effect = [0; STATUS_DEFINITION + 8];
    effect[STATUS_DEFINITION..].copy_from_slice(&(definition.as_ptr() as u64).to_le_bytes());
    let pointers = [effect.as_ptr() as u64; 2];
    let first = pointers.as_ptr() as u64;
    let mut component = [0; BUFFS_EFFECTS + 16];
    component[BUFFS_EFFECTS..][..8].copy_from_slice(&first.to_le_bytes());
    component[BUFFS_EFFECTS + 8..].copy_from_slice(&(first + 16).to_le_bytes());
    let mut definitions = HashMap::new();
    let mut names = std::collections::BTreeSet::new();
    let mut remaining = 2;
    collect_deployed_names(
        &process,
        component.as_ptr() as usize,
        &mut remaining,
        &mut definitions,
        &mut names,
    )
    .unwrap();
    assert!(names.contains("another_effect"));
    assert_eq!(names.len(), 1);
    assert_eq!(remaining, 0);
    assert!(collect_deployed_names(
        &process,
        component.as_ptr() as usize,
        &mut remaining,
        &mut definitions,
        &mut names
    )
    .is_err());
}

#[test]
fn encounter_effect_names_are_exact_and_scan_budget_is_shared() {
    let mut flags = MonsterEffects::from_name("hidden_monster");
    flags.include(MonsterEffects::from_name("capture_monster_trapped"));
    assert!(flags.hidden && flags.captured && !flags.betrayal_safe);
    assert!(!MonsterEffects::from_name("hidden_monster_effect").hidden);
    assert!(!MonsterEffects::from_name("frozen_in_time").hidden);
    flags.include(MonsterEffects::from_name("augury_boss_frozen"));
    assert!(flags.augury_frozen);
    assert!(!MonsterEffects::from_name("augury_boss_frozen_other").augury_frozen);
    assert!(!MonsterEffects::from_name("frozen_in_time").augury_frozen);
    let mut remaining = 100;
    consume_monster_effect_budget(&mut remaining, 60).unwrap();
    assert_eq!(remaining, 40);
    assert!(consume_monster_effect_budget(&mut remaining, 41).is_err());
    assert_eq!(remaining, 40);
    consume_monster_effect_budget(&mut remaining, 40).unwrap();
    assert_eq!(remaining, 0);
}

#[test]
fn enemy_effect_names_are_fresh_bounded_and_never_assume_absence_on_failure() {
    let process = Process::current_for_tests().unwrap();
    let mut name = [0u16; MAX_NAME_UNITS];
    for (unit, value) in name.iter_mut().zip("blinded".encode_utf16()) {
        *unit = value;
    }
    let mut definition = [0; DEFINITION_BUFF_TYPE + 1];
    definition[..8].copy_from_slice(&(name.as_ptr() as u64).to_le_bytes());
    let mut effect = [0; STATUS_DEFINITION + 8];
    effect[STATUS_DEFINITION..].copy_from_slice(&(definition.as_ptr() as u64).to_le_bytes());
    let pointers = [effect.as_ptr() as u64];
    let first = pointers.as_ptr() as u64;
    let mut component = [0; BUFFS_EFFECTS + 16];
    component[BUFFS_EFFECTS..][..8].copy_from_slice(&first.to_le_bytes());
    component[BUFFS_EFFECTS + 8..].copy_from_slice(&(first + 8).to_le_bytes());
    let mut cache = MonsterEffectCache::default();
    let mut names = Vec::new();
    cache
        .sample_with_names(
            &process,
            component.as_ptr() as usize,
            &mut 1,
            Some(&mut names),
        )
        .unwrap();
    assert_eq!(names, ["blinded"]);
    assert_eq!(cache.definitions.len(), 1);
    assert!(cache
        .sample_with_names(
            &process,
            component.as_ptr() as usize,
            &mut 0,
            Some(&mut Vec::new())
        )
        .is_err());
    effect[STATUS_DEFINITION..].fill(0);
    assert!(cache
        .sample_with_names(
            &process,
            component.as_ptr() as usize,
            &mut 1,
            Some(&mut Vec::new())
        )
        .is_err());
    component[BUFFS_EFFECTS..].fill(0);
    let mut names = Vec::new();
    cache
        .sample_with_names(
            &process,
            component.as_ptr() as usize,
            &mut 1,
            Some(&mut names),
        )
        .unwrap();
    assert!(
        names.is_empty(),
        "cached definitions must not keep an expired buff active"
    );
}
