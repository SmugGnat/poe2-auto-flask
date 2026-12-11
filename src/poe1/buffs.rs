//! PoE1 status effects, with separate player and nearby-monster caches.
use std::collections::{BTreeMap, HashMap};
use std::io;

use crate::entity::resolve_component;
use crate::process::Process;
use crate::rules::FORTIFICATION_BUFF;

use super::flasks::FLASK_SLOT_COUNT;
use super::offsets::*;
use super::{invalid, plausible_ptr, read_player_id, Probe};

const MAX_EFFECTS: usize = 512;
const MAX_DEFINITIONS: usize = 2048;
const MAX_NAME_UNITS: usize = 128;
pub(super) const BONE_OFFERING_BUFF: &str = "offering_defensive";
pub(crate) const EXERTED_ATTACKS_BUFF: &str = "display_num_empowered_attacks";

// The client defines these counters in BuffDefinitions.Current_StatsKey.
// Runtime stat IDs are the installed Stats table's row indices plus one.
const STACK_STATS: [(&str, u32); 3] = [
    ("endurance_charge", 0x4CCA), // actual_current_endurance_charges
    ("frenzy_charge", 0x4CCB),    // actual_current_frenzy_charges
    ("power_charge", 0x4CCC),     // actual_current_power_charges
];

const FORTIFICATION_UNCAPPED: u32 = 0x3AA6;
const FORTIFICATION_MAXIMUM: u32 = 0x3AA8;
const FORTIFICATION_CURRENT: u32 = 0x3AAC;
pub(crate) fn stack_stat_id(buff: &str) -> Option<u32> {
    STACK_STATS
        .iter()
        .find(|(id, _)| id.eq_ignore_ascii_case(buff))
        .map(|&(_, stat)| stat)
}

pub(super) fn read_stack_stats(process: &Process, probe: &Probe) -> io::Result<BTreeMap<u32, i32>> {
    let bytes = super::charge_cost::read_player_stats(process, probe.local_player)?;
    if read_player_id(process, probe.local_player)? != probe.player_id {
        return Err(invalid("PoE1 player changed during buff counter read"));
    }
    let mut stats = BTreeMap::new();
    for entry in bytes.chunks_exact(STAT_STRIDE) {
        let id = u32_at(entry, 0);
        if STACK_STATS.iter().any(|&(_, stat)| stat == id)
            || matches!(
                id,
                FORTIFICATION_CURRENT | FORTIFICATION_UNCAPPED | FORTIFICATION_MAXIMUM
            )
        {
            let value = i32::from_le_bytes(entry[4..8].try_into().expect("stat value"));
            if stats.insert(id, value).is_some() {
                return Err(invalid("PoE1 buff counter stat is duplicated"));
            }
        }
    }
    Ok(stats)
}

pub(crate) fn fortification_count(
    stats: &BTreeMap<u32, i32>,
    has_effect: bool,
    skill_scoped: bool,
) -> Option<u16> {
    let current = stats.get(&FORTIFICATION_CURRENT).copied();
    let uncapped = stats.get(&FORTIFICATION_UNCAPPED).copied();
    if skill_scoped {
        // The aggregate carries no per-skill attribution.
        return (!has_effect && current.unwrap_or(0) == 0 && uncapped.unwrap_or(0) == 0)
            .then_some(0);
    }
    let total = match (current, uncapped, stats.get(&FORTIFICATION_MAXIMUM)) {
        (Some(value), _, _) => value,
        (None, Some(value), Some(&maximum)) if value >= 0 && maximum > 0 => value.min(maximum),
        (None, Some(0) | None, _) if !has_effect => 0,
        _ => return None,
    };
    u16::try_from(total).ok()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Effect {
    pub name: String,
    pub flask_slot: Option<usize>,
    pub buff_type: u8,
    pub time_left: f32,
    pub(crate) counter: EffectCounter,
}

impl Effect {
    pub(crate) fn has_stack_counter(&self) -> bool {
        self.name != EXERTED_ATTACKS_BUFF
            && (self.name == FORTIFICATION_BUFF
                || self.counter.shows_count
                || self.counter.stacks.is_some_and(|count| count > 1)
                || stack_stat_id(&self.name).is_some())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct EffectCounter {
    pub stacks: Option<u16>,
    pub source_skill: u32,
    pub from_other_entity: bool,
    pub shows_count: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EffectsSnapshot {
    pub slots_active: [bool; FLASK_SLOT_COUNT],
    pub effects: Vec<Effect>,
}

#[derive(Debug, Clone)]
struct Definition {
    name: String,
    kind: u8,
    shows_count: bool,
}

#[derive(Debug, Default)]
pub struct EffectCache {
    component: Option<usize>,
    definitions: HashMap<usize, Definition>,
}

impl EffectCache {
    pub fn clear(&mut self) {
        self.component = None;
        self.definitions.clear();
    }
}

/// Presence-based encounter markers. These can have no countdown;
/// only the current effect list determines whether a monster is still blocked.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct MonsterEffects {
    pub hidden: bool,
    pub captured: bool,
    pub betrayal_safe: bool,
    pub augury_frozen: bool,
}

impl MonsterEffects {
    pub fn from_name(name: &str) -> Self {
        Self {
            hidden: name == "hidden_monster",
            captured: name == "capture_monster_trapped",
            betrayal_safe: name == "betrayal_target_safety_aura",
            augury_frozen: name == "augury_boss_frozen",
        }
    }

    fn include(&mut self, other: Self) {
        self.hidden |= other.hidden;
        self.captured |= other.captured;
        self.betrayal_safe |= other.betrayal_safe;
        self.augury_frozen |= other.augury_frozen;
    }
}

#[derive(Debug, Default)]
pub(super) struct MonsterEffectCache {
    definitions: HashMap<usize, MonsterEffects>,
}

impl MonsterEffectCache {
    pub fn clear(&mut self) {
        self.definitions.clear();
    }

    pub fn sample(
        &mut self,
        process: &Process,
        component: usize,
        remaining: &mut usize,
    ) -> io::Result<MonsterEffects> {
        let header = process.read_bytes(component + BUFFS_EFFECTS, 16)?;
        let first = u64_at(&header, 0) as usize;
        let last = u64_at(&header, 8) as usize;
        let count = effect_count(first, last)?;
        consume_monster_effect_budget(remaining, count)?;
        let pointers = if count == 0 {
            Vec::new()
        } else {
            process.read_bytes(first, count * 8)?
        };
        let mut result = MonsterEffects::default();
        for pointer in pointers.chunks_exact(8) {
            let at = u64_at(pointer, 0) as usize;
            if !plausible_ptr(at) {
                return Err(invalid("PoE1 monster effect pointer invalid"));
            }
            let definition = process.read_u64(at + STATUS_DEFINITION)? as usize;
            if definition == 0 {
                continue;
            }
            if !plausible_ptr(definition) {
                return Err(invalid("PoE1 monster effect definition invalid"));
            }
            if self.definitions.len() >= MAX_DEFINITIONS {
                self.definitions.clear();
            }
            let flags = match self.definitions.get(&definition) {
                Some(value) => *value,
                None => {
                    let value =
                        MonsterEffects::from_name(&read_definition(process, definition)?.name);
                    self.definitions.insert(definition, value);
                    value
                }
            };
            result.include(flags);
        }
        Ok(result)
    }
}

fn consume_monster_effect_budget(remaining: &mut usize, count: usize) -> io::Result<()> {
    *remaining = remaining
        .checked_sub(count)
        .ok_or_else(|| invalid("PoE1 nearby monster effects exceed scan budget"))?;
    Ok(())
}

/// Full names for read-only boss diagnostics, independent of the automation cache.
pub(super) fn debug_monster_names(process: &Process, component: usize) -> io::Result<Vec<String>> {
    let header = process.read_bytes(component + BUFFS_EFFECTS, 16)?;
    let first = u64_at(&header, 0) as usize;
    let count = effect_count(first, u64_at(&header, 8) as usize)?;
    let pointers = if count == 0 {
        Vec::new()
    } else {
        process.read_bytes(first, count * 8)?
    };
    let mut names = Vec::new();
    for pointer in pointers.chunks_exact(8) {
        let at = u64_at(pointer, 0) as usize;
        if !plausible_ptr(at) {
            return Err(invalid("PoE1 diagnostic monster effect pointer invalid"));
        }
        let definition = process.read_u64(at + STATUS_DEFINITION)? as usize;
        if definition == 0 {
            continue;
        }
        if !plausible_ptr(definition) {
            return Err(invalid("PoE1 diagnostic monster effect definition invalid"));
        }
        names.push(read_definition(process, definition)?.name);
    }
    names.sort();
    names.dedup();
    Ok(names)
}

#[derive(Default)]
pub(super) struct BoneOfferingEffects {
    definitions: HashMap<usize, bool>,
}

impl BoneOfferingEffects {
    pub(super) fn contains(
        &mut self,
        process: &Process,
        component: usize,
        remaining: &mut usize,
    ) -> io::Result<bool> {
        let header = process.read_bytes(component + BUFFS_EFFECTS, 16)?;
        let first = u64_at(&header, 0) as usize;
        let count = effect_count(first, u64_at(&header, 8) as usize)?;
        *remaining = remaining
            .checked_sub(count)
            .ok_or_else(|| invalid("PoE1 offering effect read limit exceeded"))?;
        if count == 0 {
            return Ok(false);
        }
        let pointers = process.read_bytes(first, count * 8)?;
        for pointer in pointers.chunks_exact(8) {
            let at = u64_at(pointer, 0) as usize;
            if !plausible_ptr(at) {
                return Err(invalid("PoE1 offering effect pointer invalid"));
            }
            let definition = process.read_u64(at + STATUS_DEFINITION)? as usize;
            if definition == 0 {
                continue;
            }
            if !plausible_ptr(definition) {
                return Err(invalid("PoE1 offering effect definition invalid"));
            }
            if self.definitions.len() >= MAX_DEFINITIONS {
                self.definitions.clear();
            }
            let offering = match self.definitions.entry(definition) {
                std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    *entry.insert(read_definition(process, definition)?.name == BONE_OFFERING_BUFF)
                }
            };
            if offering {
                return Ok(true);
            }
        }
        if process.read_bytes(component + BUFFS_EFFECTS, 16)? != header {
            return Err(invalid("PoE1 offering effect list changed during read"));
        }
        Ok(false)
    }
}

pub(super) fn collect_deployed_names(
    process: &Process,
    component: usize,
    remaining: &mut usize,
    definitions: &mut HashMap<usize, String>,
    names: &mut std::collections::BTreeSet<String>,
) -> io::Result<()> {
    let header = process.read_bytes(component + BUFFS_EFFECTS, 16)?;
    let first = u64_at(&header, 0) as usize;
    let count = effect_count(first, u64_at(&header, 8) as usize)?;
    *remaining = remaining
        .checked_sub(count)
        .ok_or_else(|| invalid("PoE1 deployed entity effect read limit exceeded"))?;
    if count != 0 {
        let pointers = process.read_bytes(first, count * 8)?;
        for pointer in pointers.chunks_exact(8) {
            let at = u64_at(pointer, 0) as usize;
            if !plausible_ptr(at) {
                return Err(invalid("PoE1 deployed entity effect pointer invalid"));
            }
            let definition = process.read_u64(at + STATUS_DEFINITION)? as usize;
            if definition == 0 {
                continue;
            }
            if !plausible_ptr(definition) {
                return Err(invalid("PoE1 deployed entity effect definition invalid"));
            }
            let name = match definitions.entry(definition) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => entry.insert(
                    read_definition(process, definition)?
                        .name
                        .to_ascii_lowercase(),
                ),
            };
            names.insert(name.clone());
        }
    }
    if process.read_bytes(component + BUFFS_EFFECTS, 16)? != header {
        return Err(invalid(
            "PoE1 deployed entity effect list changed during read",
        ));
    }
    Ok(())
}

pub fn sample(
    process: &Process,
    probe: &Probe,
    cache: &mut EffectCache,
) -> io::Result<EffectsSnapshot> {
    if read_player_id(process, probe.local_player)? != probe.player_id {
        cache.clear();
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "PoE1 player identity changed",
        ));
    }
    let component = match cache.component {
        Some(value) => value,
        None => {
            let value = resolve_component(process, probe.local_player, "Buffs")
                .ok_or_else(|| invalid("PoE1 player Buffs component unavailable"))?;
            cache.component = Some(value);
            value
        }
    };
    let header = process.read_bytes(component + BUFFS_EFFECTS, 16)?;
    let first = u64_at(&header, 0) as usize;
    let last = u64_at(&header, 8) as usize;
    let count = effect_count(first, last)?;
    let pointers = if count == 0 {
        Vec::new()
    } else {
        process.read_bytes(first, count * 8)?
    };

    let mut result = EffectsSnapshot {
        slots_active: [false; FLASK_SLOT_COUNT],
        effects: Vec::with_capacity(count.min(32)),
    };
    for pointer in pointers.chunks_exact(8) {
        let at = u64_at(pointer, 0) as usize;
        if !plausible_ptr(at) {
            return Err(invalid("PoE1 effect vector contains invalid entry"));
        }
        let fields = process.read_bytes(
            at + STATUS_DEFINITION,
            STATUS_SOURCE_SKILL + 4 - STATUS_DEFINITION,
        )?;
        let definition = u64_at(&fields, 0) as usize;
        if definition == 0 {
            continue;
        }
        if !plausible_ptr(definition) {
            return Err(invalid("PoE1 effect definition pointer invalid"));
        }
        let time_left = f32_at(&fields, STATUS_TIME_LEFT - STATUS_DEFINITION);
        let total_time = f32_at(&fields, STATUS_TOTAL_TIME - STATUS_DEFINITION);
        let source_id = u32::from_le_bytes(
            fields[STATUS_SOURCE_ID - STATUS_DEFINITION..STATUS_SOURCE_ID - STATUS_DEFINITION + 4]
                .try_into()
                .expect("effect source"),
        );
        let slot = i16::from_le_bytes(
            fields
                [STATUS_FLASK_SLOT - STATUS_DEFINITION..STATUS_FLASK_SLOT - STATUS_DEFINITION + 2]
                .try_into()
                .expect("effect slot"),
        );
        if cache.definitions.len() >= MAX_DEFINITIONS {
            cache.definitions.clear();
        }
        if let std::collections::hash_map::Entry::Vacant(entry) =
            cache.definitions.entry(definition)
        {
            entry.insert(read_definition(process, definition)?);
        }
        let detail = &cache.definitions[&definition];
        let active_slot = flask_slot(
            detail.kind,
            source_id,
            probe.player_id,
            slot,
            time_left,
            total_time,
        );
        if let Some(index) = active_slot {
            result.slots_active[index] = true;
        }
        result.effects.push(Effect {
            name: detail.name.clone(),
            flask_slot: active_slot,
            buff_type: detail.kind,
            time_left,
            counter: EffectCounter {
                stacks: u16::try_from(i16::from_le_bytes(
                    fields[STATUS_CHARGES - STATUS_DEFINITION
                        ..STATUS_CHARGES - STATUS_DEFINITION + 2]
                        .try_into()
                        .expect("effect charges"),
                ))
                .ok(),
                source_skill: u32::from_le_bytes(
                    fields[STATUS_SOURCE_SKILL - STATUS_DEFINITION
                        ..STATUS_SOURCE_SKILL - STATUS_DEFINITION + 4]
                        .try_into()
                        .expect("effect source skill"),
                ),
                from_other_entity: source_id != 0 && source_id != probe.player_id,
                shows_count: detail.shows_count,
            },
        });
    }
    Ok(result)
}

fn flask_slot(
    kind: u8,
    source: u32,
    player: u32,
    slot: i16,
    remaining: f32,
    total: f32,
) -> Option<usize> {
    (kind == 4
        && source == player
        && (0..FLASK_SLOT_COUNT as i16).contains(&slot)
        && total.is_finite()
        && remaining.is_finite()
        && total > 0.0
        && remaining > 0.0
        && remaining <= total + 0.25)
        .then_some(slot as usize)
}

fn read_definition(process: &Process, at: usize) -> io::Result<Definition> {
    let fields = process.read_bytes(at, DEFINITION_BUFF_TYPE + 1)?;
    let pointer = u64_at(&fields, 0) as usize;
    if !plausible_ptr(pointer) {
        return Err(invalid("PoE1 buff definition name pointer invalid"));
    }
    let utf16 = process.read_bytes(pointer, MAX_NAME_UNITS * 2)?;
    let mut chars = Vec::with_capacity(32);
    let mut terminated = false;
    for pair in utf16.chunks_exact(2) {
        let code = u16::from_le_bytes([pair[0], pair[1]]);
        if code == 0 {
            terminated = true;
            break;
        }
        chars.push(code);
    }
    if !terminated {
        return Err(invalid("unterminated PoE1 buff name"));
    }
    let name = String::from_utf16(&chars).map_err(|_| invalid("invalid PoE1 buff name"))?;
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err(invalid("invalid PoE1 buff definition name"));
    }
    Ok(Definition {
        name,
        kind: fields[DEFINITION_BUFF_TYPE],
        shows_count: fields[DEFINITION_SHOW_COUNT] == 1,
    })
}

fn effect_count(first: usize, last: usize) -> io::Result<usize> {
    if first == 0 && last == 0 {
        return Ok(0);
    }
    if !plausible_ptr(first) || last < first || (last - first) % 8 != 0 {
        return Err(invalid("PoE1 status-effect vector malformed"));
    }
    let count = (last - first) / 8;
    if count > MAX_EFFECTS {
        return Err(invalid("PoE1 status-effect vector exceeds limit"));
    }
    Ok(count)
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("bounded pointer"))
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("bounded integer"))
}

fn f32_at(bytes: &[u8], at: usize) -> f32 {
    f32::from_le_bytes(bytes[at..at + 4].try_into().expect("bounded float"))
}

#[cfg(test)]
mod tests {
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
        effect[STATUS_DEFINITION..]
            .copy_from_slice(&(other_definition.as_ptr() as u64).to_le_bytes());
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
}
