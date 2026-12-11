use super::*;

fn snapshot() -> BossSnapshot {
    BossSnapshot {
        identity: (1, 42, 1000),
        metadata: "Metadata/Monsters/TestBoss".into(),
        detail: Ok(BossDetail {
            distance: 20,
            life: 100,
            total_life: 100,
            targetable: 1,
            targetable_extra: Ok(TargetableExtra {
                quest_state: 4,
                hidden_flags: 0x101,
            }),
            friendly: false,
            encounter: Encounter::Ordinary,
            eligible: Some(true),
            state_machine: Ok(Some(vec![StateValue {
                name: "phase".into(),
                value: 1,
            }])),
            buffs: Ok(vec!["test_invulnerability".into()]),
            mods: Ok(vec!["test_mod".into()]),
            stats: Ok(BTreeMap::from([(101, 1), (202, 5)])),
        }),
    }
}

#[test]
fn boss_reporter_prints_first_snapshot_then_only_changes_and_handles_departures() {
    let mut reporter = BossReporter::default();
    let mut boss = snapshot();
    let first = reporter.report(&[boss.clone()], Duration::from_millis(1234), "Test area");
    assert!(first.contains("[+1.234s] | Area: Test area"));
    assert!(first.contains("[new observation]"));
    assert!(first.contains("(100.000%)"));
    assert!(first.contains("test_invulnerability"));
    assert!(first.contains("101(0x65)=1"));
    assert!(first.contains("[0] phase=1"));
    assert!(reporter
        .report(&[boss.clone()], Duration::from_secs(2), "Test area")
        .is_empty());
    let detail = boss.detail.as_mut().unwrap();
    detail.buffs = Ok(Vec::new());
    detail.stats.as_mut().unwrap().insert(101, 0);
    detail.state_machine.as_mut().unwrap().as_mut().unwrap()[0].value = 2;
    detail.targetable_extra.as_mut().unwrap().hidden_flags = 0;
    let changed = reporter.report(&[boss.clone()], Duration::from_millis(2250), "Test area");
    assert!(changed.contains("removed [test_invulnerability]"));
    assert!(changed.contains("101 (0x65): 1 -> 0"));
    assert!(changed.contains("phase=1 -> phase=2"));
    assert!(changed.contains("Hidden flags 0x0"));
    assert!(!changed.contains("test_mod"));
    assert!(reporter
        .report(&[], Duration::from_secs(3), "Test area")
        .contains("Boss 42 no longer"));
    assert!(reporter
        .report(&[boss], Duration::from_secs(4), "Test area")
        .contains("Boss stats (2"));
}

#[test]
fn failed_boss_fields_are_distinct_from_verified_empty_lists() {
    let mut boss = snapshot();
    boss.detail.as_mut().unwrap().buffs = Err("read failed".into());
    boss.detail.as_mut().unwrap().eligible = None;
    boss.detail.as_mut().unwrap().targetable_extra = Err("read failed".into());
    boss.detail.as_mut().unwrap().state_machine = Err("read failed".into());
    let text = BossReporter::default().report(&[boss], Duration::ZERO, "Test area");
    assert!(text.contains("Nearby eligible unknown"));
    assert!(text.contains("Boss buffs: unavailable (read failed)"));
    assert!(text.contains("Boss states: unavailable (read failed)"));
    assert!(text.contains("Hidden flags: unavailable (read failed)"));
    assert!(!text.contains("Boss buffs (0)"));
}

#[test]
fn interrupted_observations_reset_state_and_distinguish_empty_or_unresolved_components() {
    let mut reporter = BossReporter::default();
    let mut boss = snapshot();
    reporter.report(&[boss.clone()], Duration::ZERO, "Test area");
    assert!(reporter
        .interrupted(Duration::from_secs(1), "area changed")
        .contains("interrupted (area changed)"));
    assert!(reporter
        .interrupted(Duration::from_secs(2), "still waiting")
        .is_empty());
    let detail = boss.detail.as_mut().unwrap();
    detail.total_life = 0;
    detail.state_machine = Ok(None);
    let resumed = reporter.report(&[boss.clone()], Duration::from_secs(3), "New area");
    assert!(resumed.contains("[new observation]"));
    assert!(resumed.contains("StateMachine component not found/unresolved"));
    assert!(resumed.contains("unknown %"));
    boss.detail.as_mut().unwrap().state_machine = Ok(Some(Vec::new()));
    let empty = reporter.report(&[boss], Duration::from_secs(4), "New area");
    assert!(empty.contains("Boss states (0)"));
}

fn state_name_descriptor(name: &[u8]) -> [u8; 32] {
    assert_eq!(name.last(), Some(&0));
    let length = name.len() - 1;
    let mut descriptor = [0u8; 32];
    let capacity = if length < 16 {
        descriptor[..name.len()].copy_from_slice(name);
        15
    } else {
        descriptor[..8].copy_from_slice(&(name.as_ptr() as u64).to_le_bytes());
        length
    };
    descriptor[16..24].copy_from_slice(&(length as u64).to_le_bytes());
    descriptor[24..32].copy_from_slice(&(capacity as u64).to_le_bytes());
    descriptor
}

#[test]
fn state_machine_reads_current_signed_values_and_inline_or_heap_names_with_bounds() {
    let process = Process::current_for_tests().unwrap();
    let mut names = vec![0u8; STATE_MACHINE_NAME_STRIDE + 32];
    names[..32].copy_from_slice(&state_name_descriptor(b"phase\0"));
    names[STATE_MACHINE_NAME_STRIDE..]
        .copy_from_slice(&state_name_descriptor(b"boss_vulnerability_state\0"));
    let mut definitions = [0u8; STATE_MACHINE_NAMES + 8];
    definitions[STATE_MACHINE_NAMES..].copy_from_slice(&(names.as_ptr() as u64).to_le_bytes());
    let mut values = [1i64, -9_007_199_254_740_993];
    let mut component = [0u8; STATE_MACHINE_VALUES + 16];
    component[STATE_MACHINE_STATES_PTR..STATE_MACHINE_STATES_PTR + 8]
        .copy_from_slice(&(definitions.as_ptr() as u64).to_le_bytes());
    let first = values.as_ptr() as u64;
    component[STATE_MACHINE_VALUES..STATE_MACHINE_VALUES + 8].copy_from_slice(&first.to_le_bytes());
    component[STATE_MACHINE_VALUES + 8..].copy_from_slice(&(first + 16).to_le_bytes());
    let states = read_state_machine(&process, component.as_ptr() as usize).unwrap();
    assert_eq!(
        states[0],
        StateValue {
            name: "phase".into(),
            value: 1
        }
    );
    assert_eq!(
        states[1],
        StateValue {
            name: "boss_vulnerability_state".into(),
            value: values[1]
        }
    );
    values[0] = 2;
    assert_eq!(
        read_state_machine(&process, component.as_ptr() as usize).unwrap()[0].value,
        values[0]
    );
    component[STATE_MACHINE_VALUES + 8..]
        .copy_from_slice(&(first + ((MAX_STATES + 1) * 8) as u64).to_le_bytes());
    assert!(read_state_machine(&process, component.as_ptr() as usize).is_err());
    component[STATE_MACHINE_VALUES + 8..].copy_from_slice(&(first + 1).to_le_bytes());
    assert!(read_state_machine(&process, component.as_ptr() as usize).is_err());
    component[STATE_MACHINE_VALUES..].fill(0);
    assert!(read_state_machine(&process, component.as_ptr() as usize)
        .unwrap()
        .is_empty());
}

#[test]
fn state_names_reject_invalid_lengths_pointers_encoding_and_terminators() {
    let process = Process::current_for_tests().unwrap();
    for name in [
        b"\xff\0".as_slice(),
        b"phase\n\0".as_slice(),
        b"\0".as_slice(),
    ] {
        assert!(read_state_name(&process, &state_name_descriptor(name)).is_err());
    }
    let mut descriptor = state_name_descriptor(b"phase\0");
    descriptor[5] = b'x';
    assert!(read_state_name(&process, &descriptor).is_err());
    descriptor[16..24].copy_from_slice(&((MAX_STATE_NAME + 1) as u64).to_le_bytes());
    assert!(read_state_name(&process, &descriptor).is_err());
    descriptor[..8].copy_from_slice(&1u64.to_le_bytes());
    descriptor[16..24].copy_from_slice(&20u64.to_le_bytes());
    descriptor[24..32].copy_from_slice(&31u64.to_le_bytes());
    assert!(read_state_name(&process, &descriptor).is_err());
    descriptor[24..32].copy_from_slice(&19u64.to_le_bytes());
    assert!(read_state_name(&process, &descriptor).is_err());
}

#[test]
fn hidden_fields_are_read_separately_from_the_targetability_word() {
    let process = Process::current_for_tests().unwrap();
    let mut component = [0u8; TARGETABLE_EXTRA + 8];
    component[TARGETABLE_FLAG..TARGETABLE_FLAG + 4].copy_from_slice(&0x10101u32.to_le_bytes());
    component[TARGETABLE_EXTRA + 2] = 4;
    component[TARGETABLE_EXTRA + 4..].copy_from_slice(&0x10203u32.to_le_bytes());
    assert_eq!(
        read_targetable_extra(&process, component.as_ptr() as usize).unwrap(),
        TargetableExtra {
            quest_state: 4,
            hidden_flags: 0x10203,
        }
    );
}
