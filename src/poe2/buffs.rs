//! PoE2-specific active effects, lock probes and debug buff scanning.
use std::collections::HashMap;
use std::io;

use crate::process::Process;

use super::memory::resolve_component;
use super::memory::{f32_at, i16_at, invalid, read_utf16_z, u32_at, u64_at, valid_ptr};
use super::offsets::buffs::*;
use super::{Probe, FLASK_SLOT_COUNT};

const MAX_STATUS_EFFECTS: usize = 512;

const MAX_BUFF_NAME_CHARS: usize = 128;

// Auto mode reads one contiguous block containing every status field it needs.
const FAST_STATUS_START: usize = STATUS_BUFF_DEFINITION_PTR;
const FAST_STATUS_LEN: usize = STATUS_FLASK_SLOT + 2 - FAST_STATUS_START;
const STACK_METADATA_LEN: usize = BUFF_DEFINITION_MAX_STACKS + 4 - BUFF_DEFINITION_MERGE_MODE;
const INDEPENDENT_STACK_MERGE_MODE: u32 = 1;

const KNOWN_FLASK_BUFFS: &[&str] = &[
    "flask_effect_life",
    "flask_effect_life_not_removed_when_full",
    "flask_effect_mana",
    "flask_effect_mana_not_removed_when_full",
    "flask_instant_mana_recovery_at_end_of_effect",
];

#[derive(Debug, Clone, PartialEq)]
pub struct StatusEffect {
    pub definition_name: Option<String>,
    definition: Option<usize>,
    pub source_entity_id: Option<u32>,
    pub flask_slot: Option<i16>,
    pub buff_type: Option<u8>,
    pub total_time: Option<f32>,
    pub time_left: Option<f32>,
    pub charges: Option<u16>,
    pub source_skill: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EffectsSnapshot {
    pub status_effect_count: usize,
    pub effects: Vec<StatusEffect>,
}

impl StatusEffect {
    pub(crate) fn matches_source(
        &self,
        player_id: u32,
        skill_matches: impl FnOnce(u32) -> Option<bool>,
    ) -> Option<bool> {
        let entity = self.source_entity_id?;
        if entity != 0 && entity != player_id {
            return Some(false);
        }
        // Internal counters can omit entity attribution while retaining the
        // full originating skill ID. Require that ID to resolve on this player.
        skill_matches(self.source_skill?)
    }
}

pub(crate) fn stack_count<'a>(
    process: &Process,
    effects: impl Iterator<Item = &'a StatusEffect>,
    mut matches_source: impl FnMut(&StatusEffect) -> Option<bool>,
) -> Option<u16> {
    let mut definition = None;
    let mut has_multiple = false;
    let mut maximum = 0;
    let mut total = 0u32;
    for effect in effects {
        if !matches_source(effect)? {
            continue;
        }
        let address = effect.definition?;
        if let Some(previous) = definition.replace(address) {
            if previous != address {
                return None;
            }
            has_multiple = true;
        }
        let charges = effect.charges?;
        maximum = maximum.max(charges);
        total += u32::from(charges);
    }

    if !has_multiple {
        return Some(maximum);
    }
    let metadata = process
        .read_exact::<STACK_METADATA_LEN>(definition? + BUFF_DEFINITION_MERGE_MODE)
        .ok()?;
    if independent_stacks(&metadata) {
        u16::try_from(total).ok()
    } else {
        Some(maximum)
    }
}

fn independent_stacks(metadata: &[u8; STACK_METADATA_LEN]) -> bool {
    u32_at(metadata, 0) == INDEPENDENT_STACK_MERGE_MODE
        && u32_at(
            metadata,
            BUFF_DEFINITION_MAX_STACKS - BUFF_DEFINITION_MERGE_MODE,
        ) > 1
}

pub(crate) fn player_effects(process: &Process, probe: &Probe) -> io::Result<EffectsSnapshot> {
    super::reader::with_player(process, probe, || {
        sample_entity_effects(process, probe.local_player)
    })
}

impl EffectsSnapshot {
    pub(crate) fn grace_period(&self) -> Option<bool> {
        if self.effects.iter().any(|effect| {
            matches!(
                effect.definition_name.as_deref(),
                Some("grace_period" | "cutscene_grace_period")
            )
        }) {
            Some(true)
        } else {
            (self.status_effect_count == self.effects.len()).then_some(false)
        }
    }
}

pub(super) fn entity_effects(process: &Process, entity: usize) -> io::Result<Vec<StatusEffect>> {
    let sample = sample_entity_effects(process, entity)?;
    if sample.status_effect_count != sample.effects.len() {
        return Err(invalid("PoE2 status effect name is unavailable"));
    }
    Ok(sample.effects)
}

pub(super) fn entity_has_definition(
    process: &Process,
    entity: usize,
    definition: usize,
) -> io::Result<bool> {
    let buffs = super::memory::component(process, entity, "Buffs")?;
    has_definition_in_vector(process, buffs + BUFFS_STATUS_EFFECT_VECTOR, definition)
}

fn has_definition_in_vector(
    process: &Process,
    address: usize,
    definition: usize,
) -> io::Result<bool> {
    use super::memory::vector;
    let header = process.read_exact::<16>(address)?;
    let pointers = vector(process, address, 8, MAX_STATUS_EFFECTS)?;
    let mut found = false;
    for row in pointers.chunks_exact(8) {
        let effect = u64_at(row, 0) as usize;
        if !valid_ptr(effect) {
            return Err(invalid("PoE2 command target effect is invalid"));
        }
        let current = process.read_u64(effect + STATUS_BUFF_DEFINITION_PTR)? as usize;
        if !valid_ptr(current) {
            return Err(invalid(
                "PoE2 command target buff definition is unavailable",
            ));
        }
        found |= current == definition;
    }
    if process.read_exact::<16>(address)? != header {
        return Err(invalid("PoE2 command target effects changed during read"));
    }
    Ok(found)
}

fn sample_entity_effects(process: &Process, entity: usize) -> io::Result<EffectsSnapshot> {
    let buffs = super::memory::component(process, entity, "Buffs")?;
    let pointers = super::memory::vector(
        process,
        buffs + BUFFS_STATUS_EFFECT_VECTOR,
        8,
        MAX_STATUS_EFFECTS,
    )?;
    let effects = pointers
        .chunks_exact(8)
        .filter_map(|entry| {
            let address = super::memory::u64_at(entry, 0) as usize;
            if !super::memory::valid_ptr(address) {
                return None;
            }
            let effect = read_status_effect(process, address);
            effect.definition_name.is_some().then_some(effect)
        })
        .collect();
    Ok(EffectsSnapshot {
        status_effect_count: pointers.len() / 8,
        effects,
    })
}

#[derive(Default)]
pub(super) struct BuffCatalog {
    definitions: HashMap<usize, (String, bool)>,
    new: Vec<(String, bool)>,
}

impl BuffCatalog {
    fn observe(&mut self, process: &Process, data: &[u8]) {
        let definition = u64_at(data, STATUS_BUFF_DEFINITION_PTR - FAST_STATUS_START) as usize;
        if !valid_ptr(definition) {
            return;
        }
        let stackable = i16_at(data, STATUS_CHARGES - FAST_STATUS_START) > 0;
        if let Some((name, previously_stackable)) = self.definitions.get_mut(&definition) {
            if stackable && !*previously_stackable {
                *previously_stackable = true;
                self.new.push((name.clone(), true));
            }
            return;
        }
        let Some(name) = read_definition_name(process, definition + BUFF_DEFINITION_NAME_PTR)
        else {
            return;
        };
        if self.definitions.len() >= 2048 {
            self.definitions.clear();
        }
        self.new.push((name.clone(), stackable));
        self.definitions.insert(definition, (name, stackable));
    }

    pub(super) fn take_new(&mut self) -> Vec<(String, bool)> {
        std::mem::take(&mut self.new)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FlaskProbe {
    pub local_player: usize,
    pub player_id: u32,
    pub buffs_component: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlaskLocks {
    pub slots: [bool; FLASK_SLOT_COUNT],
}

/// Caches definition classifications for the current player chain.
pub struct FlaskLockProbe {
    pub local_player: usize,
    pub player_id: u32,
    pub buffs_component: usize,
    definition_cache: HashMap<usize, bool>,
}

pub fn resolve_flask_probe(process: &Process, vitals: &Probe) -> io::Result<FlaskProbe> {
    let (player_id, buffs_component) = resolve_player_buffs(process, vitals)?;
    let probe = FlaskProbe {
        local_player: vitals.local_player,
        player_id,
        buffs_component,
    };

    // An empty status vector is valid; a malformed one is not.
    let _ = sample_flask_effects(process, &probe)?;
    Ok(probe)
}

pub fn resolve_flask_lock_probe(process: &Process, vitals: &Probe) -> io::Result<FlaskLockProbe> {
    let (player_id, buffs_component) = resolve_player_buffs(process, vitals)?;
    let mut probe = FlaskLockProbe {
        local_player: vitals.local_player,
        player_id,
        buffs_component,
        definition_cache: HashMap::new(),
    };

    // Validate the vector and cache definitions already active at startup.
    let _ = sample_flask_locks(process, &mut probe)?;
    Ok(probe)
}

fn resolve_player_buffs(process: &Process, vitals: &Probe) -> io::Result<(u32, usize)> {
    let player_id = read_u32(process, vitals.local_player + ENTITY_ID)?;
    if player_id == 0 || player_id == u32::MAX {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("implausible player entity id: {player_id}"),
        ));
    }

    let buffs_component =
        resolve_component(process, vitals.local_player, "Buffs").ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "named Buffs component could not be resolved on the local player",
            )
        })?;
    Ok((player_id, buffs_component))
}

/// Reads active flask-slot status with the minimum data needed by auto mode.
pub fn sample_flask_locks(process: &Process, probe: &mut FlaskLockProbe) -> io::Result<FlaskLocks> {
    sample_flask_locks_with_catalog(process, probe, None)
}

pub(super) fn sample_flask_locks_with_catalog(
    process: &Process,
    probe: &mut FlaskLockProbe,
    mut catalog: Option<&mut BuffCatalog>,
) -> io::Result<FlaskLocks> {
    let current_player_id = read_u32(process, probe.local_player + ENTITY_ID)?;
    if current_player_id != probe.player_id {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "local player entity id changed",
        ));
    }

    let (first, count) = read_status_vector(process, probe.buffs_component)?;
    if count == 0 {
        return Ok(FlaskLocks { slots: [false; 2] });
    }

    let pointer_bytes = process.read_bytes(first, count * 8)?;
    let mut slots = [false; FLASK_SLOT_COUNT];

    let mut pointers = pointer_bytes.chunks_exact(8);
    for pointer in pointers.by_ref() {
        let effect_ptr =
            u64::from_le_bytes(pointer.try_into().expect("8-byte pointer chunk")) as usize;
        if !valid_ptr(effect_ptr) {
            return Err(invalid(
                "Buffs status-effect vector contains an invalid pointer",
            ));
        }

        let bytes = process.read_bytes(effect_ptr + FAST_STATUS_START, FAST_STATUS_LEN)?;
        if let Some(catalog) = catalog.as_deref_mut() {
            catalog.observe(process, &bytes);
        }
        let definition = u64_at(&bytes, STATUS_BUFF_DEFINITION_PTR - FAST_STATUS_START) as usize;
        let total_time = f32_at(&bytes, STATUS_TOTAL_TIME - FAST_STATUS_START);
        let time_left = f32_at(&bytes, STATUS_TIME_LEFT - FAST_STATUS_START);
        let source = u32_at(&bytes, STATUS_SOURCE_ENTITY_ID - FAST_STATUS_START);
        let slot = i16_at(&bytes, STATUS_FLASK_SLOT - FAST_STATUS_START);

        let Ok(slot) = flask_lock_slot(
            probe.player_id,
            source,
            slot,
            total_time,
            time_left,
            definition,
        ) else {
            continue;
        };

        let is_lock = match probe.definition_cache.get(&definition) {
            Some(&cached) => cached,
            None => {
                let classified = classify_flask_lock_definition(process, definition)?;
                probe.definition_cache.insert(definition, classified);
                classified
            }
        };

        if is_lock {
            slots[slot] = true;
            if slots.iter().all(|&locked| locked) {
                break;
            }
        }
    }

    // The flask guard is already decided. The remaining records contribute
    // only to the catalog, even if an effect expires while they are read.
    if let Some(catalog) = catalog {
        for pointer in pointers {
            let address = u64_at(pointer, 0) as usize;
            if valid_ptr(address) {
                if let Ok(bytes) =
                    process.read_exact::<FAST_STATUS_LEN>(address + FAST_STATUS_START)
                {
                    catalog.observe(process, &bytes);
                }
            }
        }
    }

    Ok(FlaskLocks { slots })
}

/// Shared eligibility for auto mode and read-only diagnostics. Diagnostics can
/// explain a rejection without changing which records authorize automation.
fn flask_lock_slot(
    player: u32,
    source: u32,
    slot: i16,
    total: f32,
    left: f32,
    definition: usize,
) -> Result<usize, &'static str> {
    if source != player {
        return Err("source does not match player");
    }
    if !(0..FLASK_SLOT_COUNT as i16).contains(&slot) {
        return Err("flask slot is outside 0/1");
    }
    if !total.is_finite() || !left.is_finite() {
        return Err("timer is non-finite or unreadable");
    }
    if !(0.05..=60.0).contains(&total) {
        return Err("duration is outside 0.05-60 seconds");
    }
    if left <= 0.0 {
        return Err("remaining time is zero or negative");
    }
    if left > total + 0.25 {
        return Err("remaining time exceeds duration");
    }
    if !valid_ptr(definition) {
        return Err("buff definition is unavailable");
    }
    Ok(slot as usize)
}

impl StatusEffect {
    pub(super) fn flask_lock_rejection(&self, player: u32) -> Option<&'static str> {
        let Some(source) = self.source_entity_id else {
            return Some("source is unreadable");
        };
        let Some(slot) = self.flask_slot else {
            return Some("flask slot is unreadable");
        };
        if let Err(reason) = flask_lock_slot(
            player,
            source,
            slot,
            self.total_time.unwrap_or(f32::NAN),
            self.time_left.unwrap_or(f32::NAN),
            self.definition.unwrap_or(0),
        ) {
            return Some(reason);
        }
        let known = self.buff_type == Some(4)
            || self.definition_name.as_deref().is_some_and(|name| {
                KNOWN_FLASK_BUFFS.contains(&name) || name == "visual_display_buff"
            });
        (!known).then_some("definition is not classified as a flask effect")
    }
}

fn classify_flask_lock_definition(process: &Process, definition: usize) -> io::Result<bool> {
    // Common timed flask effects use type 4 and need no name lookup.
    let definition_bytes = process.read_bytes(definition, BUFF_DEFINITION_TYPE + 1)?;
    if definition_bytes[BUFF_DEFINITION_TYPE] == 4 {
        return Ok(true);
    }

    let name_ptr = u64_at(&definition_bytes, BUFF_DEFINITION_NAME_PTR) as usize;
    if !valid_ptr(name_ptr) {
        return Ok(false);
    }
    let name = read_utf16_z(process, name_ptr, MAX_BUFF_NAME_CHARS)?;

    // Some instant-recovery modifiers expose a short visual_display_buff slot state.
    Ok(KNOWN_FLASK_BUFFS.contains(&name.as_str()) || name == "visual_display_buff")
}

/// Full status reader used by --debug.
pub fn sample_flask_effects(process: &Process, probe: &FlaskProbe) -> io::Result<EffectsSnapshot> {
    let current_player_id = read_u32(process, probe.local_player + ENTITY_ID)?;
    if current_player_id != probe.player_id {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "local player entity id changed",
        ));
    }

    let (first, count) = read_status_vector(process, probe.buffs_component)?;
    let mut effects = Vec::with_capacity(count);

    if count != 0 {
        let pointer_bytes = process.read_bytes(first, count * 8)?;
        for pointer in pointer_bytes.chunks_exact(8) {
            let effect_ptr =
                u64::from_le_bytes(pointer.try_into().expect("8-byte pointer chunk")) as usize;
            if valid_ptr(effect_ptr) {
                effects.push(read_status_effect(process, effect_ptr));
            }
        }
    }

    Ok(EffectsSnapshot {
        status_effect_count: count,
        effects,
    })
}

fn read_status_effect(process: &Process, address: usize) -> StatusEffect {
    let bytes = process
        .read_bytes(address + FAST_STATUS_START, FAST_STATUS_LEN)
        .ok();

    let definition = bytes
        .as_ref()
        .map(|data| u64_at(data, STATUS_BUFF_DEFINITION_PTR - FAST_STATUS_START) as usize)
        .filter(|&value| valid_ptr(value));

    let definition_name = definition.and_then(|definition| {
        read_definition_name(process, definition + BUFF_DEFINITION_NAME_PTR)
    });
    let buff_type =
        definition.and_then(|definition| read_u8(process, definition + BUFF_DEFINITION_TYPE).ok());

    let source_skill = process
        .read_i32(address + STATUS_SOURCE_SKILL)
        .ok()
        .map(|id| id as u32);

    StatusEffect {
        definition_name,
        definition,
        source_entity_id: bytes
            .as_ref()
            .map(|data| u32_at(data, STATUS_SOURCE_ENTITY_ID - FAST_STATUS_START)),
        flask_slot: bytes
            .as_ref()
            .map(|data| i16_at(data, STATUS_FLASK_SLOT - FAST_STATUS_START)),
        buff_type,
        total_time: bytes
            .as_ref()
            .map(|data| f32_at(data, STATUS_TOTAL_TIME - FAST_STATUS_START))
            .filter(|value| value.is_finite()),
        time_left: bytes
            .as_ref()
            .map(|data| f32_at(data, STATUS_TIME_LEFT - FAST_STATUS_START))
            .filter(|value| value.is_finite()),
        charges: bytes
            .as_ref()
            .and_then(|data| u16::try_from(i16_at(data, STATUS_CHARGES - FAST_STATUS_START)).ok()),
        source_skill,
    }
}

fn read_status_vector(process: &Process, buffs_component: usize) -> io::Result<(usize, usize)> {
    let header = process.read_bytes(buffs_component + BUFFS_STATUS_EFFECT_VECTOR, 16)?;
    let first = u64_at(&header, 0) as usize;
    let last = u64_at(&header, 8) as usize;

    if first == 0 && last == 0 {
        return Ok((0, 0));
    }
    if !valid_ptr(first) || last < first {
        return Err(invalid("Buffs status-effect vector has an invalid range"));
    }
    let bytes = last - first;
    if bytes % 8 != 0 {
        return Err(invalid("Buffs status-effect vector is not pointer-aligned"));
    }
    let count = bytes / 8;
    if count > MAX_STATUS_EFFECTS {
        return Err(invalid(format!("implausible status-effect count: {count}")));
    }
    Ok((first, count))
}

fn read_definition_name(process: &Process, name_ptr_field: usize) -> Option<String> {
    let name_ptr = read_ptr(process, name_ptr_field)?;
    let name = read_utf16_z(process, name_ptr, MAX_BUFF_NAME_CHARS).ok()?;
    if name.is_empty() || name.chars().any(|ch| ch.is_control() || ch == '\u{fffd}') {
        return None;
    }
    Some(name)
}

fn read_ptr(process: &Process, address: usize) -> Option<usize> {
    let value = process.read_u64(address).ok()? as usize;
    valid_ptr(value).then_some(value)
}

fn read_u8(process: &Process, address: usize) -> io::Result<u8> {
    Ok(process.read_bytes(address, 1)?[0])
}

fn read_u32(process: &Process, address: usize) -> io::Result<u32> {
    let bytes = process.read_bytes(address, 4)?;
    Ok(u32::from_le_bytes(
        bytes.try_into().expect("fixed 4-byte read"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poe2_status_reads_empowerment_source_and_scopes_unattributed_counters() {
        let process = Process::current_for_tests().unwrap();
        let mut name = [0u16; MAX_BUFF_NAME_CHARS];
        for (slot, unit) in name
            .iter_mut()
            .zip("display_num_empowered_attacks".encode_utf16())
        {
            *slot = unit;
        }
        let mut definition = [0u8; BUFF_DEFINITION_TYPE + 1];
        definition[..8].copy_from_slice(&(name.as_ptr() as u64).to_le_bytes());
        let mut status = [0u8; 0x50];
        status[STATUS_BUFF_DEFINITION_PTR..STATUS_BUFF_DEFINITION_PTR + 8]
            .copy_from_slice(&(definition.as_ptr() as u64).to_le_bytes());
        status[STATUS_CHARGES..STATUS_CHARGES + 2].copy_from_slice(&3i16.to_le_bytes());
        let skill_id = 0x8505_0040u32;
        status[0x44..0x48].copy_from_slice(&skill_id.to_le_bytes());
        // The following pointer bytes must not be interpreted as the skill ID.
        status[0x48..].copy_from_slice(&0x0000_0079_d351_e283u64.to_le_bytes());
        std::hint::black_box((&name, &definition, &status));
        let mut effect = read_status_effect(&process, status.as_ptr() as usize);
        assert_eq!(
            effect.definition_name.as_deref(),
            Some("display_num_empowered_attacks")
        );
        assert_eq!(effect.source_entity_id, Some(0));
        assert_eq!(effect.source_skill, Some(skill_id));
        assert_eq!(effect.charges, Some(3));
        let matched = |id| Some(id == skill_id);
        assert_eq!(effect.matches_source(646, matched), Some(true));
        assert_eq!(
            stack_count(&process, [&effect].into_iter(), |e| e
                .matches_source(646, matched)),
            Some(3)
        );
        assert_eq!(effect.matches_source(646, |_| Some(false)), Some(false));
        assert_eq!(effect.matches_source(646, |_| None), None);
        effect.source_entity_id = Some(646);
        assert_eq!(effect.matches_source(646, matched), Some(true));
        effect.source_entity_id = Some(647);
        assert_eq!(effect.matches_source(646, matched), Some(false));
        effect.source_entity_id = None;
        assert_eq!(effect.matches_source(646, matched), None);
        effect.source_entity_id = Some(0);
        effect.source_skill = None;
        assert_eq!(effect.matches_source(646, matched), None);
    }

    #[test]
    fn independent_stacks_require_the_merge_mode_and_an_explicit_multistack_cap() {
        let mut metadata = [0; STACK_METADATA_LEN];
        metadata[0] = 1;
        assert!(!independent_stacks(&metadata));
        metadata[BUFF_DEFINITION_MAX_STACKS - BUFF_DEFINITION_MERGE_MODE] = 10;
        assert!(independent_stacks(&metadata));
        metadata[0] = 4;
        metadata[BUFF_DEFINITION_TYPE - BUFF_DEFINITION_MERGE_MODE] = 1;
        assert!(!independent_stacks(&metadata));
    }

    #[test]
    fn incomplete_status_reads_cannot_clear_grace_period() {
        let mut effects = EffectsSnapshot {
            status_effect_count: 1,
            effects: Vec::new(),
        };
        assert_eq!(effects.grace_period(), None);
        effects.effects.push(StatusEffect {
            definition_name: Some("grace_period".into()),
            definition: None,
            source_entity_id: None,
            flask_slot: None,
            buff_type: None,
            total_time: None,
            time_left: None,
            charges: None,
            source_skill: None,
        });
        assert_eq!(effects.grace_period(), Some(true));
        effects.effects[0].definition_name = Some("cutscene_grace_period".into());
        assert_eq!(effects.grace_period(), Some(true));
        effects.effects[0].definition_name = Some("flask_effect_life".into());
        assert_eq!(effects.grace_period(), Some(false));
    }
}

#[cfg(test)]
mod command_tests {
    use super::*;

    #[test]
    fn command_buff_gate_matches_definitions_and_rejects_incomplete_effects() {
        let process = Process::current_for_tests().unwrap();
        let definitions = [[0u8; 8]; 3];
        let mut first = [0u8; STATUS_BUFF_DEFINITION_PTR + 8];
        let mut second = first;
        first[STATUS_BUFF_DEFINITION_PTR..]
            .copy_from_slice(&(definitions[0].as_ptr() as u64).to_le_bytes());
        second[STATUS_BUFF_DEFINITION_PTR..]
            .copy_from_slice(&(definitions[1].as_ptr() as u64).to_le_bytes());
        let effects = [first.as_ptr() as u64, second.as_ptr() as u64];
        let header = [
            effects.as_ptr() as u64,
            effects.as_ptr() as u64 + std::mem::size_of_val(&effects) as u64,
        ];
        let address = header.as_ptr() as usize;
        assert!(
            has_definition_in_vector(&process, address, definitions[0].as_ptr() as usize).unwrap()
        );
        assert!(
            !has_definition_in_vector(&process, address, definitions[2].as_ptr() as usize).unwrap()
        );

        second[STATUS_BUFF_DEFINITION_PTR..].fill(0);
        assert!(
            has_definition_in_vector(&process, address, definitions[0].as_ptr() as usize).is_err()
        );
    }
}

#[cfg(test)]
mod flask_tests;
