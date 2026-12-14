//! PoE2 state discovery and validated, read-only resource pools.
use std::collections::HashSet;
use std::io;
use std::sync::Arc;

use crate::game_state::{LiveVitals, VitalPool, MAX_VITAL_TOTAL};
use crate::process::{PeSection, Process};

use super::memory::prioritized_offsets;
use super::offsets::*;

const MAX_METADATA_CHARS: usize = 256;

#[derive(Debug)]
pub struct Probe {
    pub text_section: PeSection,
    pub aob_match_count: usize,
    pub game_state_slot: usize,
    pub game_state: usize,
    pub in_game_state: usize,
    pub area_instance: usize,
    pub area_instance_offset: usize,
    pub local_player: usize,
    pub local_player_offset: usize,
    pub metadata: String,
    pub life_component: usize,
    pub health: VitalPool,
    pub mana: Option<VitalPool>,
    pub energy_shield: Option<VitalPool>,
    pub(super) data: Arc<super::metadata::Metadata>,
}

pub fn probe(process: &Process) -> io::Result<Probe> {
    let text_section = process.find_pe_section(".text")?;
    let matches =
        process.scan_pattern(text_section.address, text_section.size, &GAME_STATE_PATTERN)?;

    if matches.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "current GameState AOB signature was not found in .text",
        ));
    }

    let mut last_error = None;
    for &instruction in &matches {
        match probe_from_game_state_match(process, instruction, matches.len(), text_section.clone())
        {
            Ok(probe) => {
                probe.data.prepare(process, &probe.text_section);
                return Ok(probe);
            }
            Err(error) => last_error = Some(error),
        }
    }

    Err(last_error.unwrap_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "GameState signature matched, but no valid in-game player chain was found",
        )
    }))
}

// Re-resolve after an area or player transition without rescanning the executable section.
pub fn refresh(process: &Process, previous: &Probe) -> io::Result<Probe> {
    let Some(game_state) = read_ptr(process, previous.game_state_slot) else {
        return probe(process);
    };

    match probe_from_game_state_root(
        process,
        previous.game_state_slot,
        game_state,
        previous.aob_match_count,
        previous.text_section.clone(),
    ) {
        Ok(mut probe) => {
            if previous.data.invalidated() {
                probe.data.prepare(process, &probe.text_section);
            } else {
                probe.data = Arc::clone(&previous.data);
            }
            Ok(probe)
        }
        Err(error) => {
            if read_ptr(process, previous.game_state_slot).is_none() {
                probe(process)
            } else {
                Err(error)
            }
        }
    }
}

// Area and player identity checks make stale pointers fail closed. Each VitalStruct is read in one
// compact block instead of several separate process reads.
pub fn sample_vitals(process: &Process, probe: &Probe) -> io::Result<LiveVitals> {
    let area_instance = read_ptr(process, probe.in_game_state + probe.area_instance_offset)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "AreaInstance is unavailable"))?;
    if area_instance != probe.area_instance {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "AreaInstance changed",
        ));
    }

    let local_player = read_ptr(process, area_instance + probe.local_player_offset)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "LocalPlayer is unavailable"))?;
    if local_player != probe.local_player {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "LocalPlayer changed",
        ));
    }

    read_life_vitals(process, probe.life_component)
}

fn probe_from_game_state_match(
    process: &Process,
    instruction: usize,
    aob_match_count: usize,
    text_section: PeSection,
) -> io::Result<Probe> {
    let displacement = process.read_i32(instruction + 3)? as i64;
    let game_state_slot = add_signed(instruction + 7, displacement)?;
    let game_state = read_ptr(process, game_state_slot).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("GameState slot 0x{game_state_slot:016X} was null or unreadable"),
        )
    })?;

    probe_from_game_state_root(
        process,
        game_state_slot,
        game_state,
        aob_match_count,
        text_section,
    )
}

fn probe_from_game_state_root(
    process: &Process,
    game_state_slot: usize,
    game_state: usize,
    aob_match_count: usize,
    text_section: PeSection,
) -> io::Result<Probe> {
    let states = in_game_state_candidates(process, game_state);
    if states.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "GameState was readable, but it did not expose any candidate game states",
        ));
    }

    for &in_game_state in &states {
        if let Some(probe) = try_player_chain(
            process,
            &text_section,
            aob_match_count,
            game_state_slot,
            game_state,
            in_game_state,
            IN_GAME_STATE_AREA_INSTANCE,
            AREA_INSTANCE_LOCAL_PLAYER,
        ) {
            return Ok(probe);
        }
    }

    let player_offsets = prioritized_offsets(AREA_INSTANCE_LOCAL_PLAYER, 0x560, 0x640, 8);
    for &in_game_state in &states {
        for &player_offset in &player_offsets {
            if player_offset == AREA_INSTANCE_LOCAL_PLAYER {
                continue;
            }
            if let Some(probe) = try_player_chain(
                process,
                &text_section,
                aob_match_count,
                game_state_slot,
                game_state,
                in_game_state,
                IN_GAME_STATE_AREA_INSTANCE,
                player_offset,
            ) {
                return Ok(probe);
            }
        }
    }

    let area_offsets = prioritized_offsets(IN_GAME_STATE_AREA_INSTANCE, 0x250, 0x2D0, 8);
    for &in_game_state in &states {
        for &area_offset in &area_offsets {
            if area_offset == IN_GAME_STATE_AREA_INSTANCE {
                continue;
            }
            for &player_offset in &player_offsets {
                if let Some(probe) = try_player_chain(
                    process,
                    &text_section,
                    aob_match_count,
                    game_state_slot,
                    game_state,
                    in_game_state,
                    area_offset,
                    player_offset,
                ) {
                    return Ok(probe);
                }
            }
        }
    }

    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "GameState resolved at 0x{game_state:016X}, but no validated local player/Life chain was found"
        ),
    ))
}

#[allow(clippy::too_many_arguments)]
fn try_player_chain(
    process: &Process,
    text_section: &PeSection,
    aob_match_count: usize,
    game_state_slot: usize,
    game_state: usize,
    in_game_state: usize,
    area_instance_offset: usize,
    local_player_offset: usize,
) -> Option<Probe> {
    let area_instance = read_ptr(process, in_game_state + area_instance_offset)?;
    let local_player = read_ptr(process, area_instance + local_player_offset)?;
    let metadata = read_metadata(process, local_player)?;

    if !metadata.starts_with("Metadata/Characters/") {
        return None;
    }

    let life_component = super::memory::component(process, local_player, "Life").ok()?;
    let vitals = read_life_vitals(process, life_component).ok()?;
    if vitals.health.current <= 0 {
        return None;
    }

    Some(Probe {
        text_section: text_section.clone(),
        aob_match_count,
        game_state_slot,
        game_state,
        in_game_state,
        area_instance,
        area_instance_offset,
        local_player,
        local_player_offset,
        metadata,
        life_component,
        health: vitals.health,
        mana: vitals.mana,
        energy_shield: vitals.energy_shield,
        data: Arc::default(),
    })
}

fn in_game_state_candidates(process: &Process, game_state: usize) -> Vec<usize> {
    let mut result = Vec::with_capacity(GAME_STATE_SLOT_COUNT + 1);
    let mut seen = HashSet::with_capacity(GAME_STATE_SLOT_COUNT + 1);

    if let Some(vector_first) = read_ptr(process, game_state + GAME_STATE_CURRENT_STATE_PTR) {
        if let Some(active_state) = read_ptr(process, vector_first) {
            if seen.insert(active_state) {
                result.push(active_state);
            }
        }
    }

    for index in 0..GAME_STATE_SLOT_COUNT {
        let address = game_state + GAME_STATE_STATES + index * GAME_STATE_SLOT_STRIDE;
        if let Some(state) = read_ptr(process, address) {
            if seen.insert(state) {
                result.push(state);
            }
        }
    }

    result
}

pub(super) fn read_metadata(process: &Process, entity: usize) -> Option<String> {
    let details = read_ptr(process, entity + ENTITY_DETAILS_PTR)?;
    read_std_wstring(process, details + ENTITY_DETAILS_NAME)
}

pub(super) fn with_player<T>(
    process: &Process,
    probe: &Probe,
    read: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    let identity = || {
        if read_ptr(process, probe.in_game_state + probe.area_instance_offset)
            != Some(probe.area_instance)
            || read_ptr(process, probe.area_instance + probe.local_player_offset)
                != Some(probe.local_player)
        {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "PoE2 player changed",
            ));
        }
        let id = entity_id(process, probe.local_player)?;
        if id == 0 || id >= 0x4000_0000 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "PoE2 player ID unavailable",
            ));
        }
        Ok(id)
    };
    let before = identity()?;
    let result = read()?;
    if identity()? != before {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "PoE2 player changed",
        ));
    }
    Ok(result)
}

pub(crate) fn entity_id(process: &Process, entity: usize) -> io::Result<u32> {
    Ok(u32::from_le_bytes(
        process.read_exact(entity + super::offsets::buffs::ENTITY_ID)?,
    ))
}

pub(crate) fn sample_ward(process: &Process, probe: &Probe) -> io::Result<VitalPool> {
    with_player(process, probe, || {
        let pool = read_vital(process, probe.life_component, LIFE_WARD, "Runic Ward")?;
        if !(0..=pool.total).contains(&pool.current) {
            return Err(super::memory::invalid("PoE2 Runic Ward is unavailable"));
        }
        Ok(pool)
    })
}

fn read_std_wstring(process: &Process, address: usize) -> Option<String> {
    let len = process.read_i32(address + 0x10).ok()?;
    if len <= 0 || len as usize > MAX_METADATA_CHARS {
        return None;
    }

    let string_address = if len < 8 {
        address
    } else {
        read_ptr(process, address)?
    };

    process.read_utf16_len(string_address, len as usize).ok()
}

fn read_life_vitals(process: &Process, life_component: usize) -> io::Result<LiveVitals> {
    // Resource identity comes from its named structure field. A nearby block
    // can contain valid-looking numbers from another resource, especially
    // during a transition; never discover Mana by numeric plausibility.
    let health = read_vital(process, life_component, LIFE_HEALTH, "Life")?;
    if health.total <= 0 {
        return Err(super::memory::invalid("PoE2 Life pool is unavailable"));
    }
    let mana = read_vital(process, life_component, LIFE_MANA, "Mana")?;
    let energy_shield = read_vital(process, life_component, LIFE_ENERGY_SHIELD, "Shield")?;
    Ok(LiveVitals {
        health,
        mana: (mana.total > 0).then_some(mana),
        energy_shield: Some(energy_shield),
    })
}

fn read_vital(
    process: &Process,
    life_component: usize,
    offset: usize,
    label: &str,
) -> io::Result<VitalPool> {
    // Include the owning Life pointer in the same compact read as the values.
    let bytes = process.read_exact::<{ VITAL_RESERVED_FLAT + VITAL_READ_LEN - VITAL_OWNER }>(
        life_component + offset + VITAL_OWNER,
    )?;
    let owner = super::memory::u64_at(&bytes, 0) as usize;
    if owner != life_component {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            format!("PoE2 {label} resource owner changed"),
        ));
    }
    let pool = decode_vital(&bytes[VITAL_RESERVED_FLAT - VITAL_OWNER..]);
    if !valid_resource(pool) {
        return Err(super::memory::invalid(format!(
            "PoE2 {label} pool failed sanity validation"
        )));
    }
    Ok(pool)
}

// PoE2 Overflow can exceed the ordinary maximum for Life, Mana and Shield.
// Validate ownership and resource structure independently of its current level;
// retain the real count and percentage, and keep the absolute sanity bound.
fn valid_resource(pool: VitalPool) -> bool {
    if !(VitalPool { current: 0, ..pool }).looks_valid_or_zero() {
        return false;
    }
    if pool.total == 0 {
        return pool.current == 0;
    }
    (-pool.total..=MAX_VITAL_TOTAL).contains(&pool.current)
}

fn decode_vital(bytes: &[u8]) -> VitalPool {
    VitalPool {
        reserved_flat: super::memory::i32_at(bytes, 0),
        reserved_fraction: super::memory::i32_at(
            bytes,
            VITAL_RESERVED_FRACTION - VITAL_RESERVED_FLAT,
        ),
        total: super::memory::i32_at(bytes, VITAL_TOTAL - VITAL_RESERVED_FLAT),
        current: super::memory::i32_at(bytes, VITAL_CURRENT - VITAL_RESERVED_FLAT),
    }
}

fn read_ptr(process: &Process, address: usize) -> Option<usize> {
    let value = process.read_u64(address).ok()? as usize;
    super::memory::valid_ptr(value).then_some(value)
}

fn add_signed(base: usize, displacement: i64) -> io::Result<usize> {
    let value = base as i128 + displacement as i128;
    if !(0..=usize::MAX as i128).contains(&value) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "RIP-relative address overflow",
        ));
    }
    Ok(value as usize)
}

#[cfg(test)]
mod tests;
