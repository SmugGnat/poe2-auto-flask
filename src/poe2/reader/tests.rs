use super::*;

#[test]
fn offsets_start_at_center_and_expand_outward() {
    assert_eq!(
        prioritized_offsets(0x20, 0x10, 0x30, 8),
        vec![0x20, 0x18, 0x28, 0x10, 0x30]
    );
}

#[test]
fn usable_max_applies_percent_and_flat_reservation() {
    let pool = VitalPool {
        current: 700,
        total: 1_000,
        reserved_flat: 50,
        reserved_fraction: 2_023,
    };
    assert_eq!(pool.usable_max(), 747);
}

#[test]
fn reservation_rounds_up() {
    let pool = VitalPool {
        current: 99,
        total: 101,
        reserved_flat: 0,
        reserved_fraction: 100,
    };
    assert_eq!(pool.usable_max(), 99);
}

#[test]
fn unavailable_mana_must_not_resolve_to_plausible_zero_neighbors() {
    let process = Process::current_for_tests().unwrap();
    let mut life = life_memory();
    set_pool(&mut life, LIFE_ENERGY_SHIELD, pool(0, 50));
    // Simulate the Mana structure not yet initialized during reconnection.
    life[LIFE_MANA..LIFE_MANA + VITAL_CURRENT + 4].fill(0);
    std::hint::black_box(&life);

    let error = read_life_vitals(&process, life.as_ptr() as usize).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    assert!(error.to_string().contains("Mana"));

    // Recovery must read real Mana, with no cached neighboring-field offset.
    set_pool(&mut life, LIFE_MANA, pool(371, 371));
    let recovered = read_life_vitals(&process, life.as_ptr() as usize).unwrap();
    assert_eq!(recovered.mana, Some(pool(371, 371)));
    assert_eq!(recovered.energy_shield, Some(pool(0, 50)));
}

fn pool(current: i32, total: i32) -> VitalPool {
    VitalPool {
        current,
        total,
        reserved_flat: 0,
        reserved_fraction: 0,
    }
}

fn set_pool(life: &mut [u8], offset: usize, pool: VitalPool) {
    let owner = life.as_ptr() as u64;
    life[offset + VITAL_OWNER..offset + VITAL_OWNER + 8].copy_from_slice(&owner.to_le_bytes());
    for (field, value) in [
        (VITAL_RESERVED_FLAT, pool.reserved_flat),
        (VITAL_RESERVED_FRACTION, pool.reserved_fraction),
        (VITAL_TOTAL, pool.total),
        (VITAL_CURRENT, pool.current),
    ] {
        life[offset + field..offset + field + 4].copy_from_slice(&value.to_le_bytes());
    }
}

fn life_memory() -> Box<[u8]> {
    let mut life = vec![0; LIFE_WARD + VITAL_CURRENT + 4].into_boxed_slice();
    for (offset, vital) in [
        (LIFE_HEALTH, pool(555, 555)),
        (LIFE_MANA, pool(371, 371)),
        (LIFE_ENERGY_SHIELD, pool(50, 50)),
        (LIFE_WARD, pool(17, 100)),
    ] {
        set_pool(&mut life, offset, vital);
    }
    life
}

#[test]
fn fixed_resource_fields_read_their_own_pools() {
    let process = Process::current_for_tests().unwrap();
    let mut life = life_memory();
    set_pool(&mut life, LIFE_MANA, pool(179, 371));
    set_pool(&mut life, LIFE_ENERGY_SHIELD, pool(0, 50));
    let vitals = read_life_vitals(&process, life.as_ptr() as usize).unwrap();
    assert_eq!(vitals.health, pool(555, 555));
    assert_eq!(vitals.mana, Some(pool(179, 371)));
    assert_eq!(vitals.energy_shield, Some(pool(0, 50)));
}

#[test]
fn every_resource_rejects_a_changed_owner_even_with_plausible_values() {
    let process = Process::current_for_tests().unwrap();
    for offset in [LIFE_HEALTH, LIFE_MANA, LIFE_ENERGY_SHIELD, LIFE_WARD] {
        let mut life = life_memory();
        let owner = (life.as_ptr() as u64) + 8;
        life[offset + VITAL_OWNER..offset + VITAL_OWNER + 8].copy_from_slice(&owner.to_le_bytes());
        let error = read_vital(&process, life.as_ptr() as usize, offset, "test").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    }
}

#[test]
fn invalid_mana_numbers_fail_instead_of_selecting_neighboring_resources() {
    let process = Process::current_for_tests().unwrap();
    let mut life = life_memory();
    set_pool(&mut life, LIFE_MANA, pool(0, -1));
    let error = read_life_vitals(&process, life.as_ptr() as usize).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("Mana"));
}

#[test]
fn genuinely_empty_mana_is_still_valid() {
    let process = Process::current_for_tests().unwrap();
    let mut life = life_memory();
    set_pool(&mut life, LIFE_MANA, pool(0, 371));
    let vitals = read_life_vitals(&process, life.as_ptr() as usize).unwrap();
    assert_eq!(vitals.mana.unwrap().percentage(), Some(0.0));
}

#[test]
fn verified_absent_resources_are_distinct_from_uninitialized_memory() {
    let process = Process::current_for_tests().unwrap();
    let mut life = life_memory();
    set_pool(&mut life, LIFE_MANA, pool(0, 0));
    set_pool(&mut life, LIFE_ENERGY_SHIELD, pool(0, 0));
    let vitals = read_life_vitals(&process, life.as_ptr() as usize).unwrap();
    assert_eq!(vitals.mana, None);
    assert_eq!(vitals.energy_shield, Some(pool(0, 0)));
    life[LIFE_MANA + VITAL_OWNER..LIFE_MANA + VITAL_OWNER + 8].fill(0);
    assert!(read_life_vitals(&process, life.as_ptr() as usize).is_err());
}

#[test]
fn raw_read_errors_are_preserved() {
    let process = Process::current_for_tests().unwrap();
    assert!(read_vital(&process, 0, LIFE_MANA, "Mana").is_err());
}

#[test]
fn dead_life_remains_a_valid_sample_but_invalid_life_blocks_all_resources() {
    let process = Process::current_for_tests().unwrap();
    let mut life = life_memory();
    set_pool(&mut life, LIFE_HEALTH, pool(0, 555));
    let vitals = read_life_vitals(&process, life.as_ptr() as usize).unwrap();
    assert_eq!(vitals.health.current, 0);
    assert_eq!(vitals.mana, Some(pool(371, 371)));
    set_pool(&mut life, LIFE_HEALTH, pool(0, 0));
    assert!(read_life_vitals(&process, life.as_ptr() as usize).is_err());
}

#[test]
fn poe2_overflow_keeps_each_resources_real_current_and_normal_maximum() {
    let process = Process::current_for_tests().unwrap();
    for resource in [LIFE_HEALTH, LIFE_MANA, LIFE_ENERGY_SHIELD] {
        let mut life = life_memory();
        set_pool(&mut life, resource, pool(1500, 1000));
        let observed = read_life_vitals(&process, life.as_ptr() as usize)
            .expect("PoE2 resource overflow must not invalidate game state");
        let resource = match resource {
            LIFE_HEALTH => observed.health,
            LIFE_MANA => observed.mana.unwrap(),
            _ => observed.energy_shield.unwrap(),
        };
        assert_eq!(resource.current, 1500);
        assert_eq!(resource.usable_max(), 1000);
        assert_eq!(resource.percentage(), Some(150.0));
    }
}

#[test]
fn overflow_does_not_relax_resource_identity_or_sanity_checks() {
    let process = Process::current_for_tests().unwrap();
    for invalid in [
        pool(MAX_VITAL_TOTAL + 1, 1000),
        pool(1500, -1000),
        pool(1500, MAX_VITAL_TOTAL + 1),
        pool(1, 0),
        pool(-1001, 1000),
        VitalPool {
            reserved_flat: 1001,
            ..pool(1500, 1000)
        },
        VitalPool {
            reserved_fraction: 10001,
            ..pool(1500, 1000)
        },
    ] {
        let mut life = life_memory();
        set_pool(&mut life, LIFE_MANA, invalid);
        assert!(
            read_life_vitals(&process, life.as_ptr() as usize).is_err(),
            "{invalid:?}"
        );
    }
    let mut life = life_memory();
    set_pool(&mut life, LIFE_MANA, pool(1500, 1000));
    life[LIFE_MANA + VITAL_OWNER..LIFE_MANA + VITAL_OWNER + 8].fill(0);
    assert!(read_life_vitals(&process, life.as_ptr() as usize).is_err());
    assert!(
        !pool(1500, 1000).looks_valid(),
        "shared/PoE1 validation stays unchanged"
    );
}
