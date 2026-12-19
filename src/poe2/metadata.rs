//! Name-to-ID lookups against PoE2's already loaded, read-only game data.
use std::{
    collections::BTreeMap,
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, OnceLock,
    },
};

use crate::game_state::MovementState;
use crate::process::Process;

use super::memory::{component, invalid, u32_at, u64_at, valid_ptr, vector, vector_range};
use super::offsets::metadata::*;

const MAX_CACHED_FILES: usize = 8192;
const MAX_ROWS: usize = 65_536;
const MAX_NAME_DATA: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Stat {
    EnduranceCharges,
    FrenzyCharges,
    PowerCharges,
    MaximumRage,
    Rage,
    VirtualMaximumRage,
    AtMaximumRage,
    Darkness,
    MaximumDarkness,
    AtMaximumDarkness,
    HitEnemyRecently,
    ComboSkill,
    RequiredCombo,
    RequirementDifficulty,
    WardCost,
    CommandSkill,
    Commandable,
    CommandIndex,
    SummonsTotems,
    CreatesMinions,
    AmmoSkill,
    CrossbowBolts,
    AmmoPairing,
    AmmoBindsAttack,
    BaseGloryRequired,
    GloryRequired,
    CommandTargetsAlly,
}

const STAT_DEFINITIONS: [(Stat, &str); 27] = [
    (Stat::EnduranceCharges, "current_endurance_charges"),
    (Stat::FrenzyCharges, "current_frenzy_charges"),
    (Stat::PowerCharges, "current_power_charges"),
    (Stat::MaximumRage, "maximum_rage"),
    (Stat::Rage, "current_rage"),
    (Stat::VirtualMaximumRage, "virtual_maximum_rage"),
    (Stat::AtMaximumRage, "is_at_maximum_rage"),
    (Stat::Darkness, "current_darkness"),
    (Stat::MaximumDarkness, "virtual_maximum_darkness"),
    (Stat::AtMaximumDarkness, "is_at_maximum_darkness"),
    (Stat::HitEnemyRecently, "have_hit_an_enemy_recently"),
    (Stat::ComboSkill, "virtual_skill_is_combo_stacking"),
    (
        Stat::RequiredCombo,
        "virtual_skill_required_number_of_combo_stacks",
    ),
    (
        Stat::RequirementDifficulty,
        "difficulty_of_meeting_conditional_requirement_+%",
    ),
    (Stat::WardCost, "ward_cost"),
    (Stat::CommandSkill, "skill_is_command"),
    (Stat::Commandable, "is_commandable_skill"),
    (Stat::CommandIndex, "command_minion_skill_index_offset"),
    (Stat::SummonsTotems, "skill_summons_totems"),
    (Stat::CreatesMinions, "skill_creates_minions"),
    (Stat::AmmoSkill, "skill_is_crossbow_ammo_skill"),
    (Stat::CrossbowBolts, "number_of_crossbow_bolts"),
    (
        Stat::AmmoPairing,
        "active_skill_crossbow_ammo_pairing_index",
    ),
    (
        Stat::AmmoBindsAttack,
        "crossbow_ammo_skill_binds_default_attack",
    ),
    (Stat::BaseGloryRequired, "active_skill_requires_X_glory"),
    (Stat::GloryRequired, "virtual_amount_of_glory_required"),
    (
        Stat::CommandTargetsAlly,
        "command_minion_target_untargeted_ally",
    ),
];
const RESOURCE_STATS: [Stat; 7] = [
    Stat::EnduranceCharges,
    Stat::FrenzyCharges,
    Stat::PowerCharges,
    Stat::MaximumRage,
    Stat::Rage,
    Stat::VirtualMaximumRage,
    Stat::AtMaximumRage,
];
const DARKNESS_STATS: [Stat; 3] = [
    Stat::Darkness,
    Stat::MaximumDarkness,
    Stat::AtMaximumDarkness,
];
const REQUIREMENT_STATS: [Stat; 4] = [
    Stat::ComboSkill,
    Stat::RequiredCombo,
    Stat::RequirementDifficulty,
    Stat::WardCost,
];
const AMMO_STATS: [Stat; 4] = [
    Stat::AmmoSkill,
    Stat::CrossbowBolts,
    Stat::AmmoPairing,
    Stat::AmmoBindsAttack,
];
const GLORY_STATS: [Stat; 2] = [Stat::BaseGloryRequired, Stat::GloryRequired];
const SUMMON_STATS: [Stat; 2] = [Stat::SummonsTotems, Stat::CreatesMinions];
const COMMAND_FLAG: [Stat; 1] = [Stat::CommandSkill];
const COMMAND_PROPERTIES: [Stat; 2] = [Stat::Commandable, Stat::CommandIndex];
const COMMAND_TARGET_STAT: [Stat; 1] = [Stat::CommandTargetsAlly];

const POWER_STATS: [&str; 12] = [
    "is_warcry",
    "warcry_count_power_from_enemies",
    "active_skill_area_of_effect_radius",
    "warcry_monster_power_+%",
    "support_echoing_cry_warcry_monster_power_+%_final",
    "minimum_power_from_skill_specific_stat",
    "minimum_power_from_quality",
    "warcries_have_minimum_10_power",
    "warcries_have_infinite_power",
    "warcry_gain_mp_from_allies",
    "warcry_gain_mp_from_corpses",
    "warcry_only_count_heavy_stunned_mp",
];
const ENTITY_POWER_STATS: [&str; 9] = [
    "ignore_monster_power_from_self",
    "is_player",
    "virtual_additional_power_from_gruelling_madness",
    "monster_power_+_from_ancients_challenge",
    "monster_power_doubled_if_afflicted_by_abyssal_wasting",
    "afflicted_by_abyssal_wasting",
    "unique_redblade_banner_monster_power_+%_final",
    "is_hidden_monster",
    "monster_power_doubled",
];

const MOVEMENT_NAMES: [&str; 11] = [
    "Idle",
    "IdleRelaxed",
    "FloatIdle",
    "Run",
    "RunBackwards",
    "RunLeft",
    "RunRight",
    "Sprint",
    "FloatSprint",
    "SprintEnd",
    "FloatSprintEnd",
];

#[derive(Debug, Default)]
pub(super) struct Metadata {
    cache_slot: Mutex<crate::discovery_cache::DiscoveryCache<usize>>,
    cache: OnceLock<CacheRoot>,
    stale: AtomicBool,
    stats_file: OnceLock<usize>,
    effects_file: OnceLock<usize>,
    animation_file: OnceLock<usize>,
    minion_file: OnceLock<usize>,
    pub(super) trackers: super::trackers::Trackers,
    stats: OnceLock<BTreeMap<Stat, Option<u32>>>,
    movement: OnceLock<MovementIds>,
    power: OnceLock<[Option<u32>; POWER_STATS.len()]>,
    entity_power: OnceLock<[Option<u32>; ENTITY_POWER_STATS.len()]>,
    power_rules: super::monster_power::discovery::Cache,
    command_buffs: OnceLock<BTreeMap<usize, Option<usize>>>,
    command_target_types: OnceLock<Vec<bool>>,
}

#[derive(Debug)]
struct CacheRoot {
    slot: usize,
    object: usize,
}

impl Metadata {
    pub(super) fn prepare(&self, process: &Process, text: &crate::process::PeSection) {
        // Optional metadata discovery cannot prevent independent vitals/flask reads.
        let _ = self.cache_slot(process, text);
    }

    fn cache_slot(&self, process: &Process, text: &crate::process::PeSection) -> io::Result<usize> {
        self.cache_slot
            .lock()
            .map_err(|_| invalid("PoE2 metadata discovery cache is unavailable"))?
            .get_or_try_init(std::time::Instant::now(), || {
                discover_cache_slot(process, text)
            })
            .copied()
    }

    pub(super) fn invalidated(&self) -> bool {
        self.stale.load(Ordering::Relaxed)
    }

    fn stats_file(&self, process: &Process, player: usize) -> io::Result<usize> {
        cached(&self.stats_file, || {
            super::stats::stats_file(process, player)
        })
        .copied()
    }

    fn effect_file(&self, process: &Process, player: usize) -> io::Result<usize> {
        cached(&self.effects_file, || granted_effect_file(process, player)).copied()
    }

    fn related_file(
        &self,
        process: &Process,
        player: usize,
        name: &str,
        offset: usize,
        cell: &OnceLock<usize>,
    ) -> io::Result<usize> {
        cached(cell, || {
            let file = self.effect_file(process, player)?;
            let rows = file_rows(
                process,
                file,
                "Data/Balance/GrantedEffects.dat",
                GRANTED_EFFECT_ROW_STRIDE,
                MAX_ROWS,
            )?;
            let mut found = None;
            for row in rows.chunks_exact(GRANTED_EFFECT_ROW_STRIDE) {
                let key = &row[offset..offset + 16];
                if u64_at(key, 0) == 0 && u64_at(key, 8) == 0 {
                    continue;
                }
                let file = u64_at(key, 8) as usize;
                if found == Some(file) {
                    if !valid_ptr(u64_at(key, 0) as usize) {
                        return Err(invalid("PoE2 metadata row pointer is invalid"));
                    }
                    continue;
                }
                if foreign_row(process, key, name)?.is_some() {
                    if found.is_some_and(|previous| previous != file) {
                        return Err(invalid("PoE2 related metadata file is ambiguous"));
                    }
                    found = Some(file);
                }
            }
            found.ok_or_else(|| invalid("PoE2 related metadata file is unavailable"))
        })
        .copied()
    }

    fn cache_root(&self, process: &Process, player: usize) -> io::Result<&CacheRoot> {
        let root = cached(&self.cache, || {
            let slot = self.cache_slot(process, &process.find_pe_section(".text")?)?;
            let object = process.read_u64(slot)? as usize;
            if !valid_ptr(object) {
                return Err(invalid("PoE2 metadata cache is unavailable"));
            }
            let headers = process.read_bytes(object, BUCKETS * BUCKET_STRIDE)?;
            if !headers
                .chunks_exact(BUCKET_STRIDE)
                .all(|h| vector_range(h, CACHE_ENTRY_STRIDE, MAX_CACHED_FILES).is_ok())
            {
                return Err(invalid("PoE2 metadata cache structure is unrecognized"));
            }
            let stats = self.stats_file(process, player)?;
            let mut matches = 0;
            for index in 0..BUCKETS {
                matches += vector(
                    process,
                    object + index * BUCKET_STRIDE,
                    CACHE_ENTRY_STRIDE,
                    MAX_CACHED_FILES,
                )?
                .chunks_exact(CACHE_ENTRY_STRIDE)
                .filter(|r| u64_at(r, CACHE_ENTRY_FILE) as usize == stats)
                .count();
            }
            if matches != 1 {
                return Err(invalid(
                    "PoE2 metadata cache anchor is unavailable or ambiguous",
                ));
            }
            Ok(CacheRoot { slot, object })
        })?;
        if process.read_u64(root.slot)? as usize != root.object {
            self.stale.store(true, Ordering::Relaxed);
            return Err(invalid("PoE2 metadata cache changed"));
        }
        Ok(root)
    }

    fn data_file(&self, process: &Process, player: usize, name: &str) -> io::Result<usize> {
        let root = self.cache_root(process, player)?;
        let mut found = None;
        for index in 0..BUCKETS {
            for entry in vector(
                process,
                root.object + index * BUCKET_STRIDE,
                CACHE_ENTRY_STRIDE,
                MAX_CACHED_FILES,
            )?
            .chunks_exact(CACHE_ENTRY_STRIDE)
            {
                let file = u64_at(entry, CACHE_ENTRY_FILE) as usize;
                // Unloaded resources can retain a cache key with no file object.
                if file == 0 {
                    continue;
                }
                if !valid_ptr(file) {
                    return Err(invalid("PoE2 metadata file pointer is invalid"));
                }
                // Compare lengths before reading strings from unrelated loaded resources.
                if process.read_u64(file + FILE_PATH + 16)? as usize == name.len()
                    && file_identity(process, file, name).is_ok()
                    && found.replace(file).is_some()
                {
                    return Err(invalid("PoE2 metadata file is ambiguous"));
                }
            }
        }
        self.cache_root(process, player)?;
        found.ok_or_else(|| invalid("PoE2 metadata file is unavailable"))
    }

    pub(super) fn command_needs_other_minion(
        &self,
        process: &Process,
        player: usize,
        skill: usize,
    ) -> io::Result<bool> {
        let keys = self.stat_group(process, player, COMMAND_TARGET_STAT)?;
        let [required] = super::stats::skill_values(process, skill, keys)?;
        Ok(required != 0)
    }

    pub(super) fn is_command_target_type(
        &self,
        process: &Process,
        player: usize,
        minion_type: u32,
    ) -> io::Result<bool> {
        cached(&self.command_target_types, || {
            command_target_types(
                process,
                self.related_file(
                    process,
                    player,
                    "Data/Balance/MinionType.dat",
                    GRANTED_EFFECT_MINION_TYPE,
                    &self.minion_file,
                )?,
            )
        })?
        .get(minion_type as usize)
        .copied()
        .ok_or_else(|| invalid("PoE2 command target minion type is unavailable"))
    }

    pub(super) fn command_blocking_buff(
        &self,
        process: &Process,
        player: usize,
        skill: usize,
    ) -> io::Result<Option<usize>> {
        let level_key =
            process.read_exact::<16>(skill + super::offsets::skills::SKILL_LEVEL_KEY)?;
        let level = foreign_row(
            process,
            &level_key,
            "Data/Balance/GrantedEffectsPerLevel.dat",
        )?
        .ok_or_else(|| invalid("PoE2 command level metadata is unavailable"))?;
        let effect_key = process.read_exact::<16>(level)?;
        let effect = foreign_row(process, &effect_key, "Data/Balance/GrantedEffects.dat")?
            .ok_or_else(|| invalid("PoE2 command effect metadata is unavailable"))?;
        self.cache_root(process, player)?;
        let buffs = cached(&self.command_buffs, || {
            command_buffs(
                process,
                self.data_file(process, player, "Data/Balance/MinionCommands.dat")?,
            )
        })?;
        Ok(buffs.get(&effect).copied().flatten())
    }

    pub(super) fn power(
        &self,
        process: &Process,
        player: usize,
    ) -> io::Result<[u32; POWER_STATS.len()]> {
        named_stats(
            process,
            self.stats_file(process, player)?,
            &self.power,
            POWER_STATS,
        )
    }

    pub(super) fn entity_power(
        &self,
        process: &Process,
        player: usize,
    ) -> io::Result<[u32; ENTITY_POWER_STATS.len()]> {
        named_stats(
            process,
            self.stats_file(process, player)?,
            &self.entity_power,
            ENTITY_POWER_STATS,
        )
    }

    pub(super) fn power_rules(
        &self,
        process: &Process,
        player: usize,
        skill: &super::skills::Skill,
    ) -> io::Result<std::sync::Arc<super::monster_power::discovery::Values>> {
        self.power_rules.read(
            process,
            skill,
            self.power(process, player)?,
            self.entity_power(process, player)?,
        )
    }

    pub(super) fn glory(&self, process: &Process, player: usize) -> io::Result<[u32; 2]> {
        self.stat_group(process, player, GLORY_STATS)
    }

    pub(super) fn resources(&self, process: &Process, player: usize) -> io::Result<[u32; 7]> {
        self.stat_group(process, player, RESOURCE_STATS)
    }

    pub(super) fn darkness(&self, process: &Process, player: usize) -> io::Result<[u32; 3]> {
        self.stat_group(process, player, DARKNESS_STATS)
    }

    pub(super) fn hit_enemy_recently(&self, process: &Process, player: usize) -> io::Result<u32> {
        let [key] = self.stat_group(process, player, [Stat::HitEnemyRecently])?;
        Ok(key)
    }

    pub(super) fn requirements(&self, process: &Process, player: usize) -> io::Result<[u32; 4]> {
        self.stat_group(process, player, REQUIREMENT_STATS)
    }

    pub(super) fn command_flag(&self, process: &Process, player: usize) -> io::Result<u32> {
        let [flag] = self.stat_group(process, player, COMMAND_FLAG)?;
        Ok(flag)
    }

    pub(super) fn command_properties(
        &self,
        process: &Process,
        player: usize,
    ) -> io::Result<[u32; 2]> {
        self.stat_group(process, player, COMMAND_PROPERTIES)
    }

    pub(super) fn summons(&self, process: &Process, player: usize) -> io::Result<[u32; 2]> {
        self.stat_group(process, player, SUMMON_STATS)
    }

    pub(super) fn ammo(&self, process: &Process, player: usize) -> io::Result<[u32; 4]> {
        self.stat_group(process, player, AMMO_STATS)
    }

    fn stat_group<const N: usize>(
        &self,
        process: &Process,
        player: usize,
        group: [Stat; N],
    ) -> io::Result<[u32; N]> {
        let rows = cached(&self.stats, || {
            let names = STAT_DEFINITIONS.map(|(_, name)| name);
            let rows = row_ids(
                process,
                self.stats_file(process, player)?,
                "Data/Balance/Stats.dat",
                STAT_ROW_STRIDE,
                names,
            )?;
            Ok(STAT_DEFINITIONS
                .into_iter()
                .zip(rows)
                .map(|((key, _), row)| (key, row))
                .collect())
        })?;
        let mut result = [0; N];
        for (slot, key) in result.iter_mut().zip(group) {
            *slot = rows
                .get(&key)
                .copied()
                .flatten()
                .map(|row| row + 1)
                .ok_or_else(|| {
                    let name = STAT_DEFINITIONS
                        .iter()
                        .find(|(candidate, _)| *candidate == key)
                        .map_or("unknown stat", |(_, name)| *name);
                    missing_name(name)
                })?;
        }
        Ok(result)
    }

    pub(super) fn movement(
        &self,
        process: &Process,
        player: usize,
        id: u32,
    ) -> io::Result<MovementState> {
        Ok(cached(&self.movement, || {
            let file = self.related_file(
                process, player, "Data/Balance/Animation.dat", GRANTED_EFFECT_ANIMATION, &self.animation_file,
            )?;
            let rows = row_ids(process, file, "Data/Balance/Animation.dat", ANIMATION_ROW_STRIDE, MOVEMENT_NAMES)?;
            let mut ids = [0; MOVEMENT_NAMES.len()];
            for (index, row) in rows.into_iter().enumerate() {
                ids[index] = row.ok_or_else(|| missing_name(MOVEMENT_NAMES[index]))?;
            }
            let [idle, relaxed, float_idle, run, back, left, right, sprint, float_sprint, end, float_end] = ids;
            Ok(MovementIds {
                idle: [idle, relaxed, float_idle],
                running: [run, back, left, right, sprint, float_sprint],
                sprint_ending: [end, float_end],
            })
        })?.classify(id))
    }
}

fn named_stats<const N: usize>(
    process: &Process,
    file: usize,
    cache: &OnceLock<[Option<u32>; N]>,
    names: [&str; N],
) -> io::Result<[u32; N]> {
    let rows = cached(cache, || {
        row_ids(
            process,
            file,
            "Data/Balance/Stats.dat",
            STAT_ROW_STRIDE,
            names,
        )
    })?;
    let mut keys = [0; N];
    for (index, row) in rows.iter().enumerate() {
        keys[index] = row
            .map(|id| id + 1)
            .ok_or_else(|| missing_name(names[index]))?;
    }
    Ok(keys)
}

fn cached<T>(cell: &OnceLock<T>, read: impl FnOnce() -> io::Result<T>) -> io::Result<&T> {
    if let Some(value) = cell.get() {
        return Ok(value);
    }
    let value = read()?;
    let _ = cell.set(value);
    cell.get()
        .ok_or_else(|| invalid("PoE2 metadata cache was not initialized"))
}

#[derive(Debug)]
struct MovementIds {
    idle: [u32; 3],
    running: [u32; 6],
    sprint_ending: [u32; 2],
}

impl MovementIds {
    fn classify(&self, id: u32) -> MovementState {
        if self.idle.contains(&id) {
            MovementState::Idle
        } else if self.running.contains(&id) {
            MovementState::Running
        } else if self.sprint_ending.contains(&id) {
            MovementState::SprintEnding
        } else {
            MovementState::Other
        }
    }
}

fn missing_name(name: &str) -> io::Error {
    invalid(format!("PoE2 game data name is unavailable: {name}"))
}

fn row_ids<const N: usize>(
    process: &Process,
    file: usize,
    file_name: &str,
    stride: usize,
    names: [&str; N],
) -> io::Result<[Option<u32>; N]> {
    let rows = process.read_u64(file + FILE_ROWS)? as usize;
    let data = file_rows(process, file, file_name, stride, MAX_ROWS)?;
    let pointers = data
        .chunks_exact(stride)
        .map(|row| u64_at(row, 0) as usize)
        .collect::<Vec<_>>();
    if pointers.iter().any(|&pointer| !valid_ptr(pointer)) {
        return Err(invalid("PoE2 metadata name pointer is invalid"));
    }
    let first = pointers.iter().copied().min();
    let last = pointers.iter().copied().max().filter(|&ptr| valid_ptr(ptr));
    let (first, last) = first
        .zip(last)
        .ok_or_else(|| invalid("PoE2 game data names are unavailable"))?;
    if last - first > MAX_NAME_DATA {
        return Err(invalid("PoE2 game data names exceed the read limit"));
    }

    let want = names.map(|name| {
        name.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>()
    });
    let max_name = want.iter().map(Vec::len).max().unwrap_or(0);
    // The fixed-size rows and their variable-length strings occupy separate regions.
    let slab = process.read_bytes(first, last - first)?;
    let mut found = [None; N];
    for (index, pointer) in pointers.into_iter().enumerate() {
        let offset = pointer - first;
        let tail;
        let bytes = if offset + max_name <= slab.len() {
            &slab[offset..offset + max_name]
        } else {
            tail = process.read_bytes(pointer, max_name)?;
            &tail
        };
        if let Some(slot) = want.iter().position(|name| bytes.starts_with(name)) {
            if found[slot].replace(index as u32).is_some() {
                return Err(invalid("PoE2 game data name is ambiguous"));
            }
        }
    }
    if process.read_u64(file + FILE_ROWS)? as usize != rows {
        return Err(invalid("PoE2 game data table changed during read"));
    }
    Ok(found)
}

fn discover_cache_slot(process: &Process, text: &crate::process::PeSection) -> io::Result<usize> {
    let hits = process.scan_pattern(text.address, text.size, &CACHE_GETTER_PATTERN)?;
    if hits.len() != 1 {
        return Err(invalid(
            "PoE2 metadata cache getter is unavailable or ambiguous",
        ));
    }
    let instruction = hits[0] + CACHE_GETTER_PATTERN.len() - 12;
    let code = process.read_exact::<7>(instruction)?;
    let data = process.find_pe_section(".data")?;
    decode_cache_slot(instruction, &code, data.address, data.size)
}

fn decode_cache_slot(
    instruction: usize,
    code: &[u8; 7],
    data: usize,
    size: usize,
) -> io::Result<usize> {
    let slot = (instruction + code.len())
        .checked_add_signed(u32_at(code, 3) as i32 as isize)
        .filter(|&slot| slot >= data && slot.checked_add(8).is_some_and(|end| end <= data + size));
    if code[..3] != [0x48, 0x8B, 0x05] || slot.is_none() {
        return Err(invalid(
            "PoE2 metadata cache pointer instruction is unrecognized",
        ));
    }
    Ok(slot.unwrap())
}

fn file_rows(
    process: &Process,
    file: usize,
    name: &str,
    stride: usize,
    limit: usize,
) -> io::Result<Vec<u8>> {
    file_identity(process, file, name)?;
    let rows = process.read_u64(file + FILE_ROWS)? as usize;
    if !valid_ptr(rows) {
        return Err(invalid("PoE2 metadata rows are unavailable"));
    }
    let data = vector(process, rows, stride, limit)?;
    if data.is_empty() || process.read_u64(file + FILE_ROWS)? as usize != rows {
        return Err(invalid(
            "PoE2 metadata rows are empty or changed during read",
        ));
    }
    Ok(data)
}

fn checked_key(
    process: &Process,
    address: usize,
    name: &str,
    stride: usize,
) -> io::Result<(usize, usize)> {
    let key = process.read_exact::<16>(address)?;
    let row = foreign_row(process, &key, name)?
        .ok_or_else(|| invalid("PoE2 skill metadata key is empty"))?;
    let file = u64_at(&key, 8) as usize;
    let rows = process.read_u64(file + FILE_ROWS)? as usize;
    let header = process.read_exact::<16>(rows)?;
    let (first, length) = vector_range(&header, stride, MAX_ROWS)?;
    if row < first
        || row - first >= length
        || !(row - first).is_multiple_of(stride)
        || process.read_exact::<16>(address)? != key
    {
        return Err(invalid(
            "PoE2 skill metadata key is out of bounds or changed",
        ));
    }
    Ok((row, file))
}

fn granted_effect_file(process: &Process, player: usize) -> io::Result<usize> {
    use super::offsets::skills::{ACTIVE_SKILLS, SKILL_LEVEL_KEY};
    let actor = component(process, player, "Actor")?;
    let skills = vector(process, actor + ACTIVE_SKILLS, 16, 256)?;
    let mut found = None;
    for skill in skills.chunks_exact(16) {
        let address = u64_at(skill, 0) as usize;
        if !valid_ptr(address) {
            return Err(invalid("PoE2 skill pointer is invalid"));
        }
        let key = process.read_exact::<16>(address + SKILL_LEVEL_KEY)?;
        // Some engine-only/default actions have no GrantedEffects record.
        if key == [0; 16] {
            continue;
        }
        let (level, _) = checked_key(
            process,
            address + SKILL_LEVEL_KEY,
            "Data/Balance/GrantedEffectsPerLevel.dat",
            GRANTED_EFFECT_LEVEL_ROW_STRIDE,
        )?;
        let (_, file) = checked_key(
            process,
            level,
            "Data/Balance/GrantedEffects.dat",
            GRANTED_EFFECT_ROW_STRIDE,
        )?;
        if found.is_some_and(|previous| previous != file) {
            return Err(invalid("PoE2 skill metadata file is ambiguous"));
        }
        found = Some(file);
    }
    if component(process, player, "Actor")? != actor
        || vector(process, actor + ACTIVE_SKILLS, 16, 256)? != skills
    {
        return Err(invalid("PoE2 skills changed during metadata read"));
    }
    found.ok_or_else(|| invalid("PoE2 skill metadata is unavailable"))
}

pub(super) fn file_identity(process: &Process, file: usize, file_name: &str) -> io::Result<()> {
    if !valid_ptr(file) {
        return Err(invalid("PoE2 metadata file pointer is invalid"));
    }
    let path = process.read_exact::<32>(file + FILE_PATH)?;
    let path_ptr = u64_at(&path, 0) as usize;
    let len = u64_at(&path, 16) as usize;
    let cap = u64_at(&path, 24) as usize;
    if !valid_ptr(path_ptr)
        || len != file_name.len()
        || len > cap
        || cap > 8192
        || !process
            .read_utf16_len(path_ptr, len)?
            .eq_ignore_ascii_case(file_name)
    {
        return Err(invalid("PoE2 game data table identity is invalid"));
    }

    Ok(())
}

pub(super) fn foreign_row(
    process: &Process,
    key: &[u8],
    expected_file: &str,
) -> io::Result<Option<usize>> {
    let row = u64_at(key, 0) as usize;
    let file = u64_at(key, 8) as usize;
    if row == 0 && file == 0 {
        return Ok(None);
    }
    if !valid_ptr(row) || !valid_ptr(file) {
        return Err(invalid("PoE2 metadata reference is invalid"));
    }
    file_identity(process, file, expected_file)?;
    Ok(Some(row))
}

fn command_buffs(process: &Process, file: usize) -> io::Result<BTreeMap<usize, Option<usize>>> {
    use super::offsets::commands::{METADATA_BLOCKING_BUFF, METADATA_ROW_STRIDE};
    let rows = process.read_u64(file + FILE_ROWS)? as usize;
    let data = file_rows(
        process,
        file,
        "Data/Balance/MinionCommands.dat",
        METADATA_ROW_STRIDE,
        256,
    )?;
    if data.is_empty() {
        return Err(invalid("PoE2 command buff metadata is unavailable"));
    }
    let mut found = BTreeMap::new();
    for row in data.chunks_exact(METADATA_ROW_STRIDE) {
        let skill = foreign_row(process, row, "Data/Balance/GrantedEffects.dat")?
            .ok_or_else(|| invalid("PoE2 command metadata skill is unavailable"))?;
        let buff = foreign_row(
            process,
            &row[METADATA_BLOCKING_BUFF..],
            "Data/Balance/BuffDefinitions.dat",
        )?;
        if found.insert(skill, buff).is_some() {
            return Err(invalid("PoE2 command buff metadata is ambiguous"));
        }
    }
    if process.read_u64(file + FILE_ROWS)? as usize != rows {
        return Err(invalid("PoE2 game data table changed during read"));
    }
    Ok(found)
}

fn command_target_types(process: &Process, file: usize) -> io::Result<Vec<bool>> {
    use super::offsets::commands::MINION_TYPE_ROW_STRIDE;
    let rows = process.read_u64(file + FILE_ROWS)? as usize;
    let data = file_rows(
        process,
        file,
        "Data/Balance/MinionType.dat",
        MINION_TYPE_ROW_STRIDE,
        1024,
    )?;
    let targets = decode_command_target_types(&data)?;
    if process.read_u64(file + FILE_ROWS)? as usize != rows {
        return Err(invalid("PoE2 command target types changed during read"));
    }
    Ok(targets)
}

fn decode_command_target_types(data: &[u8]) -> io::Result<Vec<bool>> {
    use super::offsets::commands::{MINION_TYPE_COMMAND_TARGET, MINION_TYPE_ROW_STRIDE};
    if data.is_empty() || data.len() % MINION_TYPE_ROW_STRIDE != 0 {
        return Err(invalid("PoE2 command target type metadata is unavailable"));
    }
    data.chunks_exact(MINION_TYPE_ROW_STRIDE)
        .map(|row| match row[MINION_TYPE_COMMAND_TARGET] {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(invalid("PoE2 command target type flag is invalid")),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_definitions_and_groups_have_unique_named_entries() {
        let definitions = STAT_DEFINITIONS.iter().copied().collect::<BTreeMap<_, _>>();
        assert_eq!(definitions.len(), STAT_DEFINITIONS.len());
        let names = definitions
            .values()
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(names.len(), definitions.len());
        for group in [
            RESOURCE_STATS.as_slice(),
            DARKNESS_STATS.as_slice(),
            REQUIREMENT_STATS.as_slice(),
            AMMO_STATS.as_slice(),
            GLORY_STATS.as_slice(),
            SUMMON_STATS.as_slice(),
            COMMAND_FLAG.as_slice(),
            COMMAND_PROPERTIES.as_slice(),
            COMMAND_TARGET_STAT.as_slice(),
        ] {
            for stat in group {
                assert!(definitions.contains_key(stat));
            }
        }
    }

    #[test]
    fn cache_slot_decodes_relative_load_and_rejects_wrong_or_outside_targets() {
        let instruction = 0x1800;
        let mut code = [0x48, 0x8B, 0x05, 0, 0, 0, 0];
        code[3..].copy_from_slice(&(-0x407i32).to_le_bytes());
        assert_eq!(
            decode_cache_slot(instruction, &code, 0x1000, 0x1000).unwrap(),
            0x1400
        );
        code[3..].copy_from_slice(&(0x900i32).to_le_bytes());
        assert!(decode_cache_slot(instruction, &code, 0x1000, 0x1000).is_err());
        code[0] = 0x49;
        assert!(decode_cache_slot(instruction, &code, 0x1000, 0x3000).is_err());
    }

    #[test]
    fn failed_optional_metadata_reads_can_recover_and_success_is_cached() {
        let cell = OnceLock::new();
        assert!(cached::<usize>(&cell, || Err(invalid("not loaded yet"))).is_err());
        assert_eq!(*cached(&cell, || Ok(42)).unwrap(), 42);
        assert_eq!(
            *cached(&cell, || panic!("successful discovery must be reused")).unwrap(),
            42
        );
    }

    #[test]
    fn command_target_eligibility_uses_metadata_rows_and_rejects_unknown_flags() {
        use super::super::offsets::commands::{MINION_TYPE_COMMAND_TARGET, MINION_TYPE_ROW_STRIDE};
        let mut rows = vec![0u8; 3 * MINION_TYPE_ROW_STRIDE];
        rows[MINION_TYPE_COMMAND_TARGET] = 1;
        rows[2 * MINION_TYPE_ROW_STRIDE + MINION_TYPE_COMMAND_TARGET] = 1;
        assert_eq!(
            decode_command_target_types(&rows).unwrap(),
            vec![true, false, true]
        );
        rows[MINION_TYPE_ROW_STRIDE + MINION_TYPE_COMMAND_TARGET] = 2;
        assert!(decode_command_target_types(&rows).is_err());
        assert!(decode_command_target_types(&[]).is_err());
        assert!(decode_command_target_types(&rows[..rows.len() - 1]).is_err());
    }

    #[test]
    fn command_references_require_the_expected_table_and_allow_empty_optional_keys() {
        let process = Process::current_for_tests().unwrap();
        let name = "Data/Balance/BuffDefinitions.dat";
        let text = name.encode_utf16().collect::<Vec<_>>();
        let mut file = [0u8; FILE_PATH + 32];
        file[FILE_PATH..FILE_PATH + 8].copy_from_slice(&(text.as_ptr() as u64).to_le_bytes());
        for offset in [FILE_PATH + 16, FILE_PATH + 24] {
            file[offset..offset + 8].copy_from_slice(&(text.len() as u64).to_le_bytes());
        }
        let row = [0u8; 8];
        let mut key = [0u8; 16];
        assert_eq!(foreign_row(&process, &key, name).unwrap(), None);
        key[..8].copy_from_slice(&(row.as_ptr() as u64).to_le_bytes());
        assert!(foreign_row(&process, &key, name).is_err());
        key[8..].copy_from_slice(&(file.as_ptr() as u64).to_le_bytes());
        assert_eq!(
            foreign_row(&process, &key, name).unwrap(),
            Some(row.as_ptr() as usize)
        );
        assert!(foreign_row(&process, &key, "Data/Balance/GrantedEffects.dat").is_err());
    }

    #[test]
    fn movement_classifies_resolved_ids_even_when_rows_move() {
        let ids = MovementIds {
            idle: [23, 21, 22],
            running: [672, 37, 12, 654, 56, 90],
            sprint_ending: [99, 444],
        };
        assert_eq!(ids.classify(23), MovementState::Idle);
        assert_eq!(ids.classify(90), MovementState::Running);
        assert_eq!(ids.classify(444), MovementState::SprintEnding);
        assert_eq!(ids.classify(4), MovementState::Other);
    }
}
