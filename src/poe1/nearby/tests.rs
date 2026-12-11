use super::*;

#[test]
fn rarity_distance_counts_are_single_pass_and_cumulative() {
    let snapshot = NearbySnapshot {
        awake_nodes: 4,
        candidate_monsters: 4,
        scan_wall: Duration::ZERO,
        corpses: Vec::new(),
        nearby: vec![
            NearbyMonster {
                rarity: Rarity::Normal,
                distance_squared: 20.0 * 20.0,
            },
            NearbyMonster {
                rarity: Rarity::Magic,
                distance_squared: 60.0 * 60.0,
            },
            NearbyMonster {
                rarity: Rarity::Rare,
                distance_squared: 125.0 * 125.0,
            },
            NearbyMonster {
                rarity: Rarity::Unique,
                distance_squared: 100.0 * 100.0,
            },
        ],
    };
    assert_eq!(snapshot.counts_at(50.0), [1, 0, 0, 0]);
    assert_eq!(snapshot.counts_at(75.0), [1, 1, 0, 0]);
    assert_eq!(snapshot.counts_at(150.0), [1, 1, 1, 1]);
}

#[test]
fn living_monsters_and_dead_corpse_candidates_stay_separate() {
    let living = classify_nearby(10, Some(Rarity::Magic), 20.0 * 20.0);
    assert!(matches!(living, Some(NearbyEntity::Monster(_))));
    let corpse = classify_nearby(0, None, 20.0 * 20.0);
    assert!(matches!(corpse, Some(NearbyEntity::Corpse(_))));
    assert!(classify_nearby(-1, None, 20.0 * 20.0).is_none());
    assert!(classify_nearby(0, None, 200.0 * 200.0).is_none());

    let snapshot = NearbySnapshot {
        corpses: vec![
            NearbyCorpse {
                distance_squared: 20.0 * 20.0,
            },
            NearbyCorpse {
                distance_squared: 60.0 * 60.0,
            },
        ],
        ..NearbySnapshot::default()
    };
    assert_eq!(snapshot.corpses_at(30.0), 1);
    assert_eq!(snapshot.corpses_at(60.0), 1); // Strict radius
    assert_eq!(snapshot.corpses_at(61.0), 2);
    assert_eq!(snapshot.corpses_at(-1.0), 0);
    assert_eq!(snapshot.corpses_at(f32::NAN), 0);
    assert_eq!(snapshot.counts_at(150.0), [0; 4]);
}

#[test]
fn invalid_radius_and_bad_rarity_are_rejected() {
    assert_eq!(NearbySnapshot::default().counts_at(-1.0), [0, 0, 0, 0]);
    assert_eq!(NearbySnapshot::default().counts_at(f32::NAN), [0, 0, 0, 0]);
    assert_eq!(Rarity::parse(-1), None);
    assert_eq!(Rarity::parse(4), None);
}

#[test]
fn special_encounter_entities_are_ignored() {
    assert!(is_excluded_monster_path(
        "Metadata/Monsters/Spirit/TormentedSomething"
    ));
    assert!(!is_excluded_monster_path(
        "Metadata/Monsters/Skeletons/Skeleton"
    ));
}

#[test]
fn hidden_boss_counts_do_not_mask_active_adds_or_change_corpse_candidates() {
    let mut snapshot = NearbySnapshot::default();
    let hidden = MonsterEffects::from_name("hidden_monster");
    let frozen = MonsterEffects::from_name("augury_boss_frozen");
    for (rarity, encounter, effects) in [
        (Rarity::Unique, Encounter::Pinnacle, hidden),
        (Rarity::Unique, Encounter::Ordinary, hidden),
        (Rarity::Unique, Encounter::Ordinary, frozen),
        (
            Rarity::Unique,
            Encounter::Ordinary,
            MonsterEffects::default(),
        ),
        (
            Rarity::Normal,
            Encounter::Ordinary,
            MonsterEffects::default(),
        ),
    ] {
        if let Some(NearbyEntity::Monster(monster)) = filter_encounter(
            classify_nearby(100, Some(rarity), 20.0 * 20.0),
            encounter,
            effects,
        ) {
            snapshot.nearby.push(monster);
        }
    }
    assert_eq!(snapshot.counts_at(60.0), [1, 0, 0, 1]);
    let corpse = classify_nearby(0, None, 20.0 * 20.0);
    assert!(matches!(
        filter_encounter(corpse.clone(), Encounter::Pinnacle, hidden),
        Some(NearbyEntity::Corpse(_))
    ));
    assert!(matches!(
        filter_encounter(corpse.clone(), Encounter::Ordinary, frozen),
        Some(NearbyEntity::Corpse(_))
    ));
    assert!(matches!(
        filter_encounter(corpse, Encounter::Ordinary, hidden),
        Some(NearbyEntity::Corpse(_))
    ));
}

#[test]
fn monster_mod_vectors_are_bounded_and_static_filters_reset_with_the_area() {
    assert_eq!(monster_mod_count(0, 0).unwrap(), 0);
    assert_eq!(monster_mod_count(0x10000, 0x10000 + MOD_STRIDE).unwrap(), 1);
    assert!(monster_mod_count(0, 8).is_err());
    assert!(monster_mod_count(0x10000, 0x10001).is_err());
    assert!(monster_mod_count(0x10000, 0x10000 + (MAX_MONSTER_MODS + 1) * MOD_STRIDE).is_err());
    let mut cache = NearbyCache::default();
    cache
        .mod_definitions
        .insert(0x10000, MonsterMods::from_name("PinnacleAtlasBoss"));
    cache.clear();
    assert!(cache.mod_definitions.is_empty());
    assert!(cache.static_entities.is_empty());
    assert!(cache.last_poll.is_none());
}

#[test]
fn monster_mod_reader_handles_all_five_vectors_and_rejects_partial_entries() {
    let process = Process::current_for_tests().unwrap();
    let mut name = vec![0u16; 128];
    let text: Vec<_> = "PinnacleAtlasBoss".encode_utf16().collect();
    name[..text.len()].copy_from_slice(&text);
    let row = (name.as_ptr() as u64).to_le_bytes();
    let mut entry = [0u8; MOD_STRIDE];
    entry[MOD_DATA_PTR..MOD_DATA_PTR + 8].copy_from_slice(&(row.as_ptr() as u64).to_le_bytes());
    let mut properties = vec![0u8; MONSTER_MODS + MONSTER_MOD_VECTOR_COUNT * MOD_VECTOR_STRIDE];
    let mut definitions = HashMap::new();
    for index in 0..MONSTER_MOD_VECTOR_COUNT {
        properties.fill(0);
        let start = MONSTER_MODS + index * MOD_VECTOR_STRIDE;
        properties[start..start + 8].copy_from_slice(&(entry.as_ptr() as u64).to_le_bytes());
        properties[start + 8..start + 16]
            .copy_from_slice(&((entry.as_ptr() as u64) + MOD_STRIDE as u64).to_le_bytes());
        let mods =
            read_monster_mods(&process, properties.as_ptr() as usize, &mut definitions).unwrap();
        assert!(mods.pinnacle, "vector {index}");
        assert!(!mods.cannot_be_damaged);
    }
    let last = MONSTER_MODS + (MONSTER_MOD_VECTOR_COUNT - 1) * MOD_VECTOR_STRIDE + 8;
    properties[last..last + 8].copy_from_slice(&((entry.as_ptr() as u64) + 1).to_le_bytes());
    assert!(read_monster_mods(&process, properties.as_ptr() as usize, &mut definitions).is_err());
}

#[test]
fn live_encounter_effects_are_reread_while_definition_flags_stay_cached() {
    use super::super::offsets::{BUFFS_EFFECTS, DEFINITION_BUFF_TYPE, STATUS_DEFINITION};
    let process = Process::current_for_tests().unwrap();
    for (effect_name, encounter) in [
        ("hidden_monster", Encounter::Pinnacle),
        ("hidden_monster", Encounter::Ordinary),
        ("augury_boss_frozen", Encounter::Ordinary),
    ] {
        let mut name = vec![0u16; 128];
        let text: Vec<_> = effect_name.encode_utf16().collect();
        name[..text.len()].copy_from_slice(&text);
        let mut definition = [0u8; DEFINITION_BUFF_TYPE + 1];
        definition[..8].copy_from_slice(&(name.as_ptr() as u64).to_le_bytes());
        let mut entry = [0u8; STATUS_DEFINITION + 8];
        entry[STATUS_DEFINITION..STATUS_DEFINITION + 8]
            .copy_from_slice(&(definition.as_ptr() as u64).to_le_bytes());
        let pointers = [entry.as_ptr() as u64];
        let mut buffs = vec![0u8; BUFFS_EFFECTS + 16];
        let header = [pointers.as_ptr() as u64, pointers.as_ptr() as u64 + 8];
        for (index, value) in header.into_iter().enumerate() {
            buffs[BUFFS_EFFECTS + index * 8..BUFFS_EFFECTS + (index + 1) * 8]
                .copy_from_slice(&value.to_le_bytes());
        }
        let blocked_header = buffs[BUFFS_EFFECTS..].to_vec();
        let render = vec![0u8; RENDER_POSITION + 8];
        let mut life = vec![0u8; LIFE_CURRENT + 4];
        life[LIFE_CURRENT..].copy_from_slice(&100i32.to_le_bytes());
        let positioned = vec![0u8; POSITIONED_REACTION + 1];
        let mut properties = vec![0u8; MONSTER_RARITY + 4];
        properties[MONSTER_RARITY..].copy_from_slice(&3i32.to_le_bytes());
        let mut targetable = [0u8; TARGETABLE_FLAG + 4];
        targetable[TARGETABLE_FLAG..].copy_from_slice(&1u32.to_le_bytes());
        let components = Components {
            render: render.as_ptr() as usize,
            life: life.as_ptr() as usize,
            positioned: positioned.as_ptr() as usize,
            properties: properties.as_ptr() as usize,
            targetable: targetable.as_ptr() as usize,
            buffs: Some(buffs.as_ptr() as usize),
            has_npc: false,
            encounter,
        };
        let mut effects = MonsterEffectCache::default();
        let mut read = |observed| {
            let mut remaining = MAX_MONSTER_EFFECTS_PER_SCAN;
            read_nearby_entity(&process, observed, (0.0, 0.0), &mut effects, &mut remaining)
        };
        assert!(read(components).unwrap().is_none());
        assert_eq!(
            crate::poe1::buffs::debug_monster_names(&process, buffs.as_ptr() as usize).unwrap(),
            [effect_name]
        );
        // No timer is required. Removing the status entry must immediately allow it.
        buffs[BUFFS_EFFECTS..].fill(0);
        assert!(
            crate::poe1::buffs::debug_monster_names(&process, buffs.as_ptr() as usize)
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            read(components).unwrap(),
            Some(NearbyEntity::Monster(_))
        ));
        buffs[BUFFS_EFFECTS..].copy_from_slice(&blocked_header);
        assert!(read(components).unwrap().is_none());
        // Living-enemy filters must not silently remove existing corpse candidates.
        life[LIFE_CURRENT..].copy_from_slice(&0i32.to_le_bytes());
        assert!(matches!(
            read(components).unwrap(),
            Some(NearbyEntity::Corpse(_))
        ));
        assert!(matches!(
            read(Components {
                buffs: None,
                ..components
            })
            .unwrap(),
            Some(NearbyEntity::Corpse(_))
        ));
        life[LIFE_CURRENT..].copy_from_slice(&100i32.to_le_bytes());
        buffs[BUFFS_EFFECTS..BUFFS_EFFECTS + 8].copy_from_slice(&1u64.to_le_bytes());
        assert!(read(components).is_err());
        assert!(read(Components {
            buffs: None,
            ..components
        })
        .is_err());
    }
}
