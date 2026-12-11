use super::*;

fn section(address: usize, size: usize) -> PeSection {
    PeSection {
        name: "test".into(),
        address,
        size,
    }
}

fn stat(code: &mut Vec<u8>, key: u32) {
    code.push(0xBA);
    code.extend(key.to_le_bytes());
}

fn rarity_switch(weights: [u32; 4]) -> Vec<u8> {
    // Small four-way switch. Different test values prove the reader extracts
    // client constants instead of substituting the known game coefficients.
    let mut code = vec![0x8B, 0x8F];
    code.extend((RARITY as u32).to_le_bytes());
    code.extend([
        0x85, 0xC9, 0x74, 15, 0x83, 0xE9, 1, 0x74, 16, 0x83, 0xE9, 1, 0x74, 17, 0x83, 0xF9, 1,
        0x74, 18,
    ]);
    for value in weights {
        code.push(0xB8);
        code.extend(value.to_le_bytes());
        code.push(0xC3);
    }
    code
}

#[test]
fn decoder_ignores_embedded_data_and_immediate_bytes_that_look_like_calls() {
    let code = [
        0xB8, 0xE8, 0, 0, 0, 0xC3, 0xE8, 0xFF, 0xFF, 0xFF, 0xFF, 0x0F,
    ];
    let instructions = decode(&code, 0x1000).unwrap();
    assert_eq!(instructions.len(), 2);
    assert!(calls(&instructions).is_empty());
    assert!(decode(&[0x74, 1, 0xB8, 0, 0, 0, 0, 0xC3], 0x1000).is_err());
}

#[test]
fn selectors_extract_changed_constants_and_reject_missing_or_duplicate_checks() {
    let mut keys = [0; 12];
    keys[5..9].copy_from_slice(&[901, 902, 903, 904]);
    let mut code = Vec::new();
    for key in &keys[5..8] {
        stat(&mut code, *key);
    }
    code.extend([
        0xF7, 0xD8, 0x48, 0x8B, 0xCE, 0x1B, 0xDB, 0x83, 0xE3, 17, 0xC3,
    ]);
    assert_eq!(minimum(&decode(&code, 0x1000).unwrap(), keys).unwrap(), 17);
    let mut wrong = keys;
    wrong[7] += 20;
    assert!(minimum(&decode(&code, 0x1000).unwrap(), wrong).is_err());
    code.pop();
    code.extend([
        0xF7, 0xD8, 0x48, 0x8B, 0xCE, 0x1B, 0xDB, 0x83, 0xE3, 19, 0xC3,
    ]);
    assert!(minimum(&decode(&code, 0x1000).unwrap(), keys).is_err());
    let mut code = Vec::new();
    stat(&mut code, keys[8]);
    code.extend([0xC7, 0x87]);
    code.extend(CAST_POWER.to_le_bytes());
    code.extend(54321u32.to_le_bytes());
    code.push(0xC3);
    assert_eq!(
        infinite(&decode(&code, 0x1000).unwrap(), keys[8]).unwrap(),
        54321
    );
    assert!(infinite(&decode(&code, 0x1000).unwrap(), 999).is_err());
}

#[test]
fn rarity_switch_follows_each_rank_at_any_code_address() {
    let code = rarity_switch([3, 7, 11, 29]);
    for address in [0x1000, 0x1234_0000] {
        assert_eq!(
            rarity(&decode(&code, address).unwrap()).unwrap(),
            [3, 7, 11, 29]
        );
    }
    let mut broken = code;
    broken[9] = 100;
    assert!(rarity(&decode(&broken, 0x1000).unwrap()).is_err());
}

#[test]
fn rarity_switch_accepts_a_not_equal_default_branch() {
    let mut code = vec![0x8B, 0x8F];
    code.extend((RARITY as u32).to_le_bytes());
    code.extend([
        0x85, 0xC9, 0x74, 36, 0x83, 0xE9, 1, 0x74, 24, 0x83, 0xE9, 1, 0x74, 12, 0x83, 0xF9, 1,
        0x75, 21,
    ]);
    for (value, jump) in [(29u32, 19u8), (11, 12), (7, 5)] {
        code.push(0xB8);
        code.extend(value.to_le_bytes());
        code.extend([0xEB, jump]);
    }
    code.push(0xB8);
    code.extend(3u32.to_le_bytes());
    code.push(0xC3);
    for address in [0x1000, 0x1234_0000] {
        assert_eq!(
            rarity(&decode(&code, address).unwrap()).unwrap(),
            [3, 7, 11, 29]
        );
    }
}

#[test]
fn relation_pointer_is_relative_and_must_cover_the_whole_matrix() {
    let mut code = vec![0x48, 0x8D, 0x0D];
    code.extend((0x3000i32 - 0x1007).to_le_bytes());
    code.extend([0x84, 0x04, 0x0A, 0xC3]);
    let instructions = decode(&code, 0x1000).unwrap();
    assert_eq!(
        matrix(&instructions, &section(0x3000, MATRIX_SIZE)).unwrap(),
        Some(0x3000)
    );
    assert!(matrix(&instructions, &section(0x3000, MATRIX_SIZE - 1)).is_err());
    assert_eq!(
        matrix(
            &decode(&[0xC3], 0x1000).unwrap(),
            &section(0x3000, MATRIX_SIZE)
        )
        .unwrap(),
        None
    );
}

#[test]
fn function_index_rejects_overlaps_out_of_code_and_nonzero_padding() {
    let mut bytes = Vec::new();
    for value in [0x100u32, 0x120, 0, 0x120, 0x140, 0] {
        bytes.extend(value.to_le_bytes());
    }
    let text = section(0x1100, 0x200);
    assert_eq!(
        function_ranges(&bytes, 0x1000, &text).unwrap(),
        [(0x1100, 0x1120), (0x1120, 0x1140)]
    );
    let mut overlap = bytes.clone();
    overlap[12..16].copy_from_slice(&0x110u32.to_le_bytes());
    assert!(function_ranges(&overlap, 0x1000, &text).is_err());
    assert!(function_ranges(&bytes, 0x1000, &section(0x1100, 0x30)).is_err());
    bytes.push(1);
    assert!(function_ranges(&bytes, 0x1000, &text).is_err());
}

#[test]
fn successes_and_failures_are_cached_and_a_new_session_starts_fresh() {
    let cache = Cache::default();
    let make = || {
        Ok(Values {
            weights: [3, 7, 11, 29],
            minimum: 17,
            infinite: 54321,
            relations: vec![0; MATRIX_SIZE],
        })
    };
    let first = cache.get(1, make).unwrap();
    let second = cache
        .get(1, || panic!("successful discovery must not repeat"))
        .unwrap();
    assert!(Arc::ptr_eq(&first, &second));
    assert!(cache
        .get(2, || Err(invalid("unknown client layout")))
        .is_err());
    assert!(cache
        .get(2, || panic!(
            "failed code discovery must not repeat each tick"
        ))
        .is_err());
    assert!(Cache::default().get(2, make).is_ok());
}

#[test]
fn complete_discovery_follows_owned_pointer_graph_without_an_executable_address() {
    let process = Process::current_for_tests().unwrap();
    let mut memory = vec![0x90u8; 0x6000];
    let base = memory.as_ptr() as usize;
    let table = base + 0x2000;
    let matrix_address = base + 0x3000;
    let keys = [801, 802, 803, 804, 805, 806, 807, 808, 809, 810, 811, 812];
    let entity_keys = [901, 902, 903, 904, 905, 906, 907, 908, 909];
    let mut ranges = Vec::new();
    fn call(code: &mut Vec<u8>, start: usize, target: usize) {
        let next = start + code.len() + 5;
        code.push(0xE8);
        code.extend(((target as isize - next as isize) as i32).to_le_bytes());
    }
    let mut put = |offset: usize, code: &[u8]| {
        memory[offset..offset + code.len()].copy_from_slice(code);
        ranges.push((base + offset, base + offset + code.len()));
    };
    let mut minimum = Vec::new();
    for key in &keys[5..8] {
        stat(&mut minimum, *key);
    }
    minimum.extend([
        0xF7, 0xD8, 0x48, 0x8B, 0xCE, 0x1B, 0xDB, 0x83, 0xE3, 17, 0xC3,
    ]);
    put(0x100, &minimum);
    let mut execution = Vec::new();
    call(&mut execution, base + 0x200, base + 0x300);
    execution.push(0xC3);
    put(0x200, &execution);
    let mut calculator = Vec::new();
    stat(&mut calculator, keys[8]);
    calculator.extend([0xC7, 0x87]);
    calculator.extend(CAST_POWER.to_le_bytes());
    calculator.extend(54321u32.to_le_bytes());
    call(&mut calculator, base + 0x300, base + 0x400);
    calculator.push(0xC3);
    put(0x300, &calculator);
    let mut predicate = vec![0x48, 0x8D, 0x0D];
    predicate.extend(((matrix_address as isize - (base + 0x407) as isize) as i32).to_le_bytes());
    predicate.extend([0x84, 0x04, 0x0A]);
    call(&mut predicate, base + 0x400, base + 0x500);
    predicate.push(0xC3);
    put(0x400, &predicate);
    let mut getter = Vec::new();
    stat(&mut getter, entity_keys[0]);
    stat(&mut getter, entity_keys[2]);
    stat(&mut getter, entity_keys[3]);
    getter.extend(rarity_switch([3, 7, 11, 29]));
    getter.resize(0x200, 0x90);
    put(0x500, &getter);
    memory[0x2000 + MINIMUM_METHOD..0x2008 + MINIMUM_METHOD]
        .copy_from_slice(&(base + 0x100).to_le_bytes());
    memory[0x2000 + EXECUTION_METHOD..0x2008 + EXECUTION_METHOD]
        .copy_from_slice(&(base + 0x200).to_le_bytes());
    memory[0x3000..0x3000 + MATRIX_SIZE].fill(0xA5);
    let mut image = Image {
        process: &process,
        text: section(base, 0x1000),
        data: section(base + 0x2000, 0x4000),
        ranges,
        decoded: BTreeMap::new(),
    };
    let result = resolve(&mut image, table, keys, entity_keys).unwrap();
    assert_eq!(result.weights, [3, 7, 11, 29]);
    assert_eq!(result.minimum, 17);
    assert_eq!(result.infinite, 54321);
    assert_eq!(result.relations, vec![0xA5; MATRIX_SIZE]);
    let mut missing_modifier = entity_keys;
    missing_modifier[2] += 1000;
    assert!(resolve(&mut image, table, keys, missing_modifier).is_err());
    assert!(resolve(&mut image, table + 0x4000, keys, entity_keys).is_err());
}
