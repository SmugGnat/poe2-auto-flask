use super::*;

#[test]
fn flask_eligibility_reports_each_rejected_field_and_accepts_normal_recovery() {
    let def = 0x10000;
    assert_eq!(flask_lock_slot(7, 7, 1, 3.5, 3.0, def), Ok(1));
    assert_eq!(flask_lock_slot(7, 7, 0, 3.5, 3.0, def), Ok(0));
    for source in [0, 8, u32::MAX] {
        assert_eq!(
            flask_lock_slot(7, source, 1, 3.5, 3.0, def),
            Err("source does not match player")
        );
    }
    for slot in [-1, 2, 5] {
        assert_eq!(
            flask_lock_slot(7, 7, slot, 3.5, 3.0, def),
            Err("flask slot is outside 0/1")
        );
    }
    for total in [f32::NAN, f32::INFINITY] {
        assert_eq!(
            flask_lock_slot(7, 7, 1, total, 3.0, def),
            Err("timer is non-finite or unreadable")
        );
    }
    for total in [0.0, 0.04, 60.1] {
        assert_eq!(
            flask_lock_slot(7, 7, 1, total, 0.01, def),
            Err("duration is outside 0.05-60 seconds")
        );
    }
    for left in [0.0, -1.0] {
        assert_eq!(
            flask_lock_slot(7, 7, 1, 3.5, left, def),
            Err("remaining time is zero or negative")
        );
    }
    assert_eq!(
        flask_lock_slot(7, 7, 1, 3.5, 4.0, def),
        Err("remaining time exceeds duration")
    );
    assert_eq!(
        flask_lock_slot(7, 7, 1, 3.5, 3.0, 0),
        Err("buff definition is unavailable")
    );
}

fn set_u64(data: &mut [u8], offset: usize, value: usize) {
    data[offset..offset + 8].copy_from_slice(&(value as u64).to_le_bytes());
}

#[test]
fn raw_mana_effect_diagnostics_explain_the_same_rejections_as_the_fast_lock_reader() {
    let process = Process::current_for_tests().unwrap();
    let mut player = [0u8; ENTITY_ID + 4];
    player[ENTITY_ID..].copy_from_slice(&7u32.to_le_bytes());
    let mut name = [0u16; MAX_BUFF_NAME_CHARS];
    for (dst, unit) in name.iter_mut().zip("flask_effect_mana".encode_utf16()) {
        *dst = unit;
    }
    let mut definition = [0u8; BUFF_DEFINITION_TYPE + 1];
    set_u64(&mut definition, 0, name.as_ptr() as usize);
    definition[BUFF_DEFINITION_TYPE] = 4;
    let mut effect = [0u8; 0x50];
    set_u64(
        &mut effect,
        STATUS_BUFF_DEFINITION_PTR,
        definition.as_ptr() as usize,
    );
    effect[STATUS_TOTAL_TIME..STATUS_TOTAL_TIME + 4].copy_from_slice(&3.5f32.to_le_bytes());
    effect[STATUS_TIME_LEFT..STATUS_TIME_LEFT + 4].copy_from_slice(&3.0f32.to_le_bytes());
    effect[STATUS_SOURCE_ENTITY_ID..STATUS_SOURCE_ENTITY_ID + 4]
        .copy_from_slice(&7u32.to_le_bytes());
    effect[STATUS_FLASK_SLOT..STATUS_FLASK_SLOT + 2].copy_from_slice(&1i16.to_le_bytes());
    let pointers = [effect.as_ptr() as u64];
    let mut buffs = [0u8; BUFFS_STATUS_EFFECT_VECTOR + 16];
    set_u64(
        &mut buffs,
        BUFFS_STATUS_EFFECT_VECTOR,
        pointers.as_ptr() as usize,
    );
    set_u64(
        &mut buffs,
        BUFFS_STATUS_EFFECT_VECTOR + 8,
        pointers.as_ptr() as usize + 8,
    );
    let mut probe = FlaskLockProbe {
        local_player: player.as_ptr() as usize,
        player_id: 7,
        buffs_component: buffs.as_ptr() as usize,
        definition_cache: HashMap::new(),
    };
    std::hint::black_box((&player, &name, &definition, &effect, &pointers, &buffs));
    assert_eq!(
        sample_flask_locks(&process, &mut probe).unwrap().slots,
        [false, true]
    );
    assert_eq!(
        read_status_effect(&process, effect.as_ptr() as usize).flask_lock_rejection(7),
        None
    );
    effect[STATUS_SOURCE_ENTITY_ID..STATUS_SOURCE_ENTITY_ID + 4]
        .copy_from_slice(&0u32.to_le_bytes());
    std::hint::black_box(&effect);
    let raw = read_status_effect(&process, effect.as_ptr() as usize);
    assert_eq!(raw.definition_name.as_deref(), Some("flask_effect_mana"));
    assert_eq!(
        raw.flask_lock_rejection(7),
        Some("source does not match player")
    );
    assert_eq!(
        sample_flask_locks(&process, &mut probe).unwrap().slots,
        [false, false]
    );
    effect[STATUS_SOURCE_ENTITY_ID..STATUS_SOURCE_ENTITY_ID + 4]
        .copy_from_slice(&7u32.to_le_bytes());
    effect[STATUS_FLASK_SLOT..STATUS_FLASK_SLOT + 2].copy_from_slice(&(-1i16).to_le_bytes());
    std::hint::black_box(&effect);
    assert_eq!(
        read_status_effect(&process, effect.as_ptr() as usize).flask_lock_rejection(7),
        Some("flask slot is outside 0/1")
    );
    assert_eq!(
        sample_flask_locks(&process, &mut probe).unwrap().slots,
        [false, false]
    );
}
