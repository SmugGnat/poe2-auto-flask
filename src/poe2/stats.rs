//! On-demand PoE2 player counters for rule inspection.
use std::io;

use crate::process::Process;

use super::memory::{component, invalid, u32_at, u64_at, valid_ptr, vector};
use super::offsets::{skill_stats::*, stats::*};
use super::reader::with_player;
use super::Probe;

const MAX_SKILL_STATS: usize = 2048;
const MAX_STAT_DEPTH: usize = 8;

pub(super) enum Provider {
    Override { parent: usize },
    Computed { parent: usize, file: usize },
}

// These providers carry their own parent/control pair or a verified Stats
// file reference. Their identity does not depend on where a virtual method
// happens to be placed in this executable build.
fn provider(process: &Process, node: usize) -> io::Result<Provider> {
    if !valid_ptr(node) {
        return Err(invalid("PoE2 stat provider is unavailable"));
    }
    let header = process.read_exact::<{ OVERRIDE_RECORDS + 16 }>(node)?;
    let file = u64_at(&header, COMPUTED_FILE) as usize;
    if super::metadata::file_identity(process, file, "Data/Balance/Stats.dat").is_ok() {
        if u64_at(&header, COMPUTED_SELF) as usize != node {
            return Err(invalid("PoE2 computed stat self-reference is invalid"));
        }
        return Ok(Provider::Computed {
            parent: u64_at(&header, COMPUTED_PARENT) as usize,
            file,
        });
    }
    let interface = u64_at(&header, OVERRIDE_INTERFACE) as usize;
    let parent = u64_at(&header, OVERRIDE_PARENT) as usize;
    let control = u64_at(&header, OVERRIDE_PARENT_CONTROL) as usize;
    let module = process.main_module();
    if !(module.base_address..module.base_address + module.size as usize).contains(&interface)
        || !valid_ptr(parent)
        || parent == node
        || !valid_ptr(control)
        || process.read_i32(control + 8)? <= 0
    {
        return Err(invalid("PoE2 stat provider structure is unrecognized"));
    }
    Ok(Provider::Override { parent })
}

pub(super) fn stats_file(process: &Process, player: usize) -> io::Result<usize> {
    let stats = component(process, player, "Stats")?;
    let root = process.read_u64(stats + ITEMS)? as usize;
    let mut node = root;
    let mut seen = Vec::new();
    for _ in 0..MAX_STAT_DEPTH {
        if seen.contains(&node) {
            return Err(invalid("PoE2 stat provider parent cycle"));
        }
        seen.push(node);
        match provider(process, node)? {
            Provider::Computed { file, .. } => {
                if component(process, player, "Stats")? != stats
                    || process.read_u64(stats + ITEMS)? as usize != root
                {
                    return Err(invalid("PoE2 stat provider changed during read"));
                }
                return Ok(file);
            }
            Provider::Override { parent } => node = parent,
        }
    }
    Err(invalid(
        "PoE2 stat provider parents exceeded the read limit",
    ))
}

pub(crate) type ResourceStats = [Option<u16>; 7];

pub(crate) fn resource_value(stats: &ResourceStats, name: &str) -> Option<u16> {
    let [endurance, frenzy, power, base_rage, rage, maximum_rage, full_rage] = *stats;
    match name {
        "endurance_charge" => endurance,
        "frenzy_charge" => frenzy,
        "power_charge" => power,
        "rage" => {
            let maximum = maximum_rage.filter(|&value| value > 0);
            if full_rage == Some(1) {
                // The game can report a full pool separately from the current stat.
                if let Some(maximum) = maximum.or_else(|| base_rage.filter(|&value| value > 0)) {
                    return Some(maximum);
                }
            }
            let current = rage?;
            maximum
                .is_none_or(|maximum| current <= maximum)
                .then_some(current)
        }
        _ => None,
    }
}

fn read_tables(process: &Process, probe: &Probe) -> io::Result<[Vec<u8>; 2]> {
    with_player(process, probe, || {
        let address = component(process, probe.local_player, "Stats")?;
        let header = process.read_exact::<{ BUFFS_AND_ACTIONS - ITEMS + 8 }>(address + ITEMS)?;
        let read_table = |offset| {
            let table = u64_at(&header, offset) as usize;
            if table == 0 {
                return Ok(Vec::new());
            }
            if !valid_ptr(table) {
                return Err(invalid("PoE2 stats table is unavailable"));
            }
            vector(process, table + VALUES, 8, 8192)
        };
        let items = read_table(0);
        let runtime = read_table(BUFFS_AND_ACTIONS - ITEMS)?;
        if process.read_exact::<{ BUFFS_AND_ACTIONS - ITEMS + 8 }>(address + ITEMS)? != header {
            return Err(invalid("PoE2 stats tables changed during read"));
        }
        // A valid runtime table can still establish transient counters when
        // item stats are unavailable. The reverse risks using stale values.
        let items = if runtime.is_empty() {
            items?
        } else {
            items.unwrap_or_default()
        };
        if items.is_empty() && runtime.is_empty() {
            return Err(invalid("PoE2 stats tables are unavailable"));
        }
        Ok([items, runtime])
    })
}

pub(crate) fn read(process: &Process, probe: &Probe) -> io::Result<ResourceStats> {
    let ids = probe.data.resources(process, probe.local_player)?;
    Ok(resource_counters(&read_tables(process, probe)?, ids))
}

pub(crate) fn hit_enemy_recently(process: &Process, probe: &Probe) -> io::Result<Option<bool>> {
    let key = probe.data.hit_enemy_recently(process, probe.local_player)?;
    // Only the runtime table can confirm an explicit No. An item modifier
    // or a provider's default zero cannot establish the player's last hit.
    let [_, runtime] = read_tables(process, probe)?;
    runtime_flag(&runtime, key)
}

fn runtime_flag(entries: &[u8], key: u32) -> io::Result<Option<bool>> {
    let mut values = [None];
    merge_skill_stats(
        &mut values,
        &[key],
        entries,
        OVERRIDE_STRIDE,
        OVERRIDE_VALUE,
        |_| Ok(true),
    )?;
    match values[0] {
        Some(0) => Ok(Some(false)),
        Some(1) => Ok(Some(true)),
        None => Ok(None),
        _ => Err(invalid("PoE2 runtime flag is not a boolean")),
    }
}

fn resource_counters(tables: &[Vec<u8>; 2], ids: [u32; 7]) -> ResourceStats {
    let mut stats = [None; 7];
    for entries in tables {
        for entry in entries.chunks_exact(8) {
            let key = u32_at(entry, 0);
            if let Some(index) = ids.iter().position(|&id| id == key) {
                stats[index] = u16::try_from(u32_at(entry, 4)).ok();
            }
        }
    }
    stats
}

pub(super) fn debug_rage(process: &Process, probe: &Probe) -> io::Result<String> {
    let stats = read(process, probe)?;
    let [_, _, _, base, current, maximum, full] = stats;
    Ok(format!(
        "Rage · observed {:?} · current {current:?} · maximum {maximum:?} · base maximum {base:?} · full flag {full:?}",
        resource_value(&stats, "rage"),
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Darkness {
    pub(crate) current: u16,
    pub(crate) maximum: u16,
}

pub(crate) fn darkness(process: &Process, probe: &Probe) -> io::Result<Darkness> {
    with_player(process, probe, || {
        let keys = probe.data.darkness(process, probe.local_player)?;
        darkness_counter(entity_values(process, probe.local_player, keys)?)
    })
}

fn darkness_counter([current, maximum, full]: [i32; 3]) -> io::Result<Darkness> {
    let invalid_counter = || invalid("PoE2 Darkness counters are unavailable or inconsistent");
    let current = u16::try_from(current).map_err(|_| invalid_counter())?;
    let maximum = u16::try_from(maximum).map_err(|_| invalid_counter())?;
    if current > maximum || !(0..=1).contains(&full) || (full == 1 && maximum == 0) {
        return Err(invalid_counter());
    }
    Ok(Darkness {
        current: if full == 1 { maximum } else { current },
        maximum,
    })
}

pub(super) fn skill_values<const N: usize>(
    process: &Process,
    address: usize,
    keys: [u32; N],
) -> io::Result<[i32; N]> {
    let root = process.read_u64(address + SKILL_STATS)? as usize;
    if !valid_ptr(root) {
        return Err(invalid("PoE2 skill stats are unavailable"));
    }
    let values = provider_values(process, root, keys)?;
    if process.read_u64(address + SKILL_STATS)? as usize != root {
        return Err(invalid("PoE2 skill stats changed during read"));
    }
    Ok(values)
}

pub(super) fn entity_values<const N: usize>(
    process: &Process,
    entity: usize,
    keys: [u32; N],
) -> io::Result<[i32; N]> {
    let stats = component(process, entity, "Stats")?;
    let root = process.read_u64(stats + ITEMS)? as usize;
    let values = provider_values(process, root, keys)?;
    if process.read_u64(stats + ITEMS)? as usize != root {
        return Err(invalid("PoE2 entity stats changed during read"));
    }
    Ok(values)
}

fn provider_values<const N: usize>(
    process: &Process,
    root: usize,
    keys: [u32; N],
) -> io::Result<[i32; N]> {
    if !valid_ptr(root) {
        return Err(invalid("PoE2 stat provider is unavailable"));
    }
    let mut node = root;
    let mut values = [None; N];
    let mut seen = Vec::new();
    for _ in 0..MAX_STAT_DEPTH {
        if node == 0 || values.iter().all(Option::is_some) {
            break;
        }
        if !valid_ptr(node) {
            return Err(invalid("PoE2 skill stat parent is invalid"));
        }
        if seen.contains(&node) {
            return Err(invalid("PoE2 stat provider parent cycle"));
        }
        seen.push(node);
        node = match provider(process, node)? {
            Provider::Override { parent } => {
                let records = vector(
                    process,
                    node + OVERRIDE_RECORDS,
                    OVERRIDE_STRIDE,
                    MAX_SKILL_STATS,
                )?;
                merge_skill_stats(
                    &mut values,
                    &keys,
                    &records,
                    OVERRIDE_STRIDE,
                    OVERRIDE_VALUE,
                    |_| Ok(true),
                )?;
                parent
            }
            Provider::Computed { parent, .. } => {
                let records = vector(
                    process,
                    node + COMPUTED_RECORDS,
                    COMPUTED_STRIDE,
                    MAX_SKILL_STATS,
                )?;
                let present = process.read_u64(node + COMPUTED_PRESENT)? as usize;
                merge_skill_stats(
                    &mut values,
                    &keys,
                    &records,
                    COMPUTED_STRIDE,
                    COMPUTED_VALUE,
                    |key| {
                        if !valid_ptr(present) {
                            return Err(invalid("PoE2 computed stat bitset is unavailable"));
                        }
                        let word = process.read_i32(present + (key as usize / 32) * 4)? as u32;
                        Ok(word & (1 << (key % 32)) != 0)
                    },
                )?;
                parent
            }
        };
    }
    if node != 0 && values.iter().any(Option::is_none) {
        return Err(invalid("PoE2 skill stat parents exceeded the read limit"));
    }
    Ok(values.map(Option::unwrap_or_default))
}

pub(super) fn merge_skill_stats<const N: usize>(
    values: &mut [Option<i32>; N],
    keys: &[u32; N],
    entries: &[u8],
    stride: usize,
    value_offset: usize,
    mut present: impl FnMut(u32) -> io::Result<bool>,
) -> io::Result<()> {
    if !entries.len().is_multiple_of(stride) {
        return Err(invalid("PoE2 stat records have an invalid stride"));
    }
    let mut previous = 0;
    for entry in entries.chunks_exact(stride) {
        let key = u32_at(entry, 0);
        if key == 0 || key <= previous || key > 65_536 {
            return Err(invalid("PoE2 stat records are invalid or unordered"));
        }
        previous = key;
        let Some(index) = keys.iter().position(|&wanted| key == wanted) else {
            continue;
        };
        let slot = &mut values[index];
        // Child records override the parent, including a recorded zero.
        if slot.is_none() && present(key)? {
            *slot = Some(u32_at(entry, value_offset) as i32);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computed_provider_uses_table_identity_and_rejects_self_and_parent_cycles() {
        let process = Process::current_for_tests().unwrap();
        let name = "Data/Balance/Stats.dat".encode_utf16().collect::<Vec<_>>();
        let mut file = [0u8; 40];
        file[8..16].copy_from_slice(&(name.as_ptr() as u64).to_le_bytes());
        file[24..32].copy_from_slice(&(name.len() as u64).to_le_bytes());
        file[32..40].copy_from_slice(&(name.len() as u64).to_le_bytes());
        let mut node = [0u8; COMPUTED_PRESENT + 8];
        let address = node.as_ptr() as usize;
        node[COMPUTED_FILE..COMPUTED_FILE + 8]
            .copy_from_slice(&(file.as_ptr() as u64).to_le_bytes());
        assert!(provider(&process, address).is_err());
        node[COMPUTED_SELF..COMPUTED_SELF + 8].copy_from_slice(&(address as u64).to_le_bytes());
        assert!(matches!(
            provider(&process, address),
            Ok(Provider::Computed { .. })
        ));
        node[COMPUTED_PARENT..COMPUTED_PARENT + 8].copy_from_slice(&(address as u64).to_le_bytes());
        assert!(provider_values(&process, address, [5]).is_err());
        std::hint::black_box((&file, &node));
    }

    #[test]
    fn stat_arrays_reject_duplicates_invalid_ids_and_partial_records() {
        let mut values = [None];
        let record = [1u32.to_le_bytes(), 5u32.to_le_bytes()].concat();
        assert!(merge_skill_stats(
            &mut values,
            &[1],
            &[record.clone(), record.clone()].concat(),
            8,
            4,
            |_| Ok(true)
        )
        .is_err());
        assert!(merge_skill_stats(&mut values, &[1], &[0; 8], 8, 4, |_| Ok(true)).is_err());
        assert!(merge_skill_stats(&mut values, &[1], &record[..7], 8, 4, |_| Ok(true)).is_err());
    }

    #[test]
    fn runtime_flags_require_a_unique_explicit_boolean_in_a_valid_table() {
        let record = |key: u32, value: i32| [key.to_le_bytes(), value.to_le_bytes()].concat();
        let mut table = [record(3, 20), record(7, 0), record(9, 1)].concat();
        assert_eq!(runtime_flag(&table, 7).unwrap(), Some(false));
        assert_eq!(runtime_flag(&table, 9).unwrap(), Some(true));
        assert_eq!(runtime_flag(&table, 4).unwrap(), None);
        assert_eq!(runtime_flag(&[], 7).unwrap(), None);
        assert!(runtime_flag(&table, 3).is_err());
        assert!(runtime_flag(&record(7, -1), 7).is_err());
        table.extend(record(9, 0));
        assert!(runtime_flag(&table, 9).is_err());
        table.pop();
        assert!(runtime_flag(&table, 9).is_err());
    }

    #[test]
    fn rage_distinguishes_a_real_zero_from_an_unread_counter() {
        let mut stats = [None, None, None, None, None, Some(30), None];
        assert_eq!(resource_value(&stats, "rage"), None);
        stats[4] = Some(30);
        assert_eq!(resource_value(&stats, "rage"), Some(30));
        stats[4] = Some(0);
        assert_eq!(resource_value(&stats, "rage"), Some(0));
    }

    #[test]
    fn a_full_rage_pool_requires_a_reported_maximum() {
        let mut stats = [None, None, None, None, None, None, Some(1)];
        assert_eq!(resource_value(&stats, "rage"), None);
        stats[3] = Some(30);
        assert_eq!(resource_value(&stats, "rage"), Some(30));
        stats[5] = Some(45);
        stats[4] = Some(0);
        assert_eq!(resource_value(&stats, "rage"), Some(45));
        stats[6] = Some(0);
        assert_eq!(resource_value(&stats, "rage"), Some(0));
    }

    #[test]
    fn darkness_uses_the_character_maximum_and_preserves_real_zero() {
        assert_eq!(
            darkness_counter([10, 30, 0]).unwrap(),
            Darkness {
                current: 10,
                maximum: 30
            }
        );
        assert_eq!(darkness_counter([0, 30, 0]).unwrap().current, 0);
        assert_eq!(
            darkness_counter([35, 45, 0]).unwrap(),
            Darkness {
                current: 35,
                maximum: 45
            }
        );
        assert_eq!(darkness_counter([0, 45, 1]).unwrap().current, 45);
    }

    #[test]
    fn darkness_rejects_invalid_and_inconsistent_counters() {
        for values in [
            [-1, 30, 0],
            [31, 30, 0],
            [10, -1, 0],
            [10, 30, 2],
            [0, 0, 1],
            [0, 65_536, 0],
        ] {
            assert!(darkness_counter(values).is_err(), "{values:?}");
        }
    }
}
