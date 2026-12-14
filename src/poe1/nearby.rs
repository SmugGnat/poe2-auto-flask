//! Experimental read-only PoE1 awake-monster census.
//! Proximity-gated utility flasks and skill presets reuse the same throttled
//! snapshot in automation. --debug --nearby can also inspect it; policies
//! without an eligible proximity gate never initiate a scan.
//! Bounded std::map walk; cache entity component pointers within an area.
use std::collections::{HashMap, HashSet};
use std::io;
use std::time::{Duration, Instant};

use crate::enemy_buffs::{EnemyBuffs, EnemyEffects};
use crate::entity::resolve_component;
use crate::process::Process;

use super::buffs::{MonsterEffectCache, MonsterEffects};
use super::nearby_filters::{is_excluded_monster_path, is_harbinger, Encounter, MonsterMods};
use super::offsets::nearby::*;
use super::offsets::{MOD_DATA_PTR, MOD_STRIDE};
use super::{invalid, plausible_ptr, read_metadata, read_ptr, Probe};

mod diagnostics;
pub(crate) use diagnostics::{BossReporter, NearbyDiagnostic};

const MAX_MAP_NODES: usize = 1500;
const MAX_NEARBY_MONSTERS: usize = 512;
const MAX_NEARBY_CORPSES: usize = 512;
const MAX_STATIC_CACHE: usize = 2500;
const MAX_COMPONENTS: usize = 50;
const MAX_GRID_DISTANCE: f32 = 150.0;
const WORLD_TO_GRID: f32 = 250.0 / 23.0;
const REFRESH_DELAY: Duration = Duration::from_millis(750);
const MAX_MONSTER_MODS: usize = 128;
const MAX_MONSTER_EFFECTS_PER_SCAN: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rarity {
    Normal,
    Magic,
    Rare,
    Unique,
}

impl Rarity {
    fn parse(value: i32) -> Option<Self> {
        Some(match value {
            0 => Self::Normal,
            1 => Self::Magic,
            2 => Self::Rare,
            3 => Self::Unique,
            _ => return None,
        })
    }

    fn index(self) -> usize {
        match self {
            Self::Normal => 0,
            Self::Magic => 1,
            Self::Rare => 2,
            Self::Unique => 3,
        }
    }
}

#[derive(Debug, Clone)]
pub struct NearbyMonster {
    pub rarity: Rarity,
    /// Squared distance, in the same grid units used by GameHelper's circles.
    pub distance_squared: f32,
}

/// A dead, hostile monster entity that still appears targetable. This is a
/// conservative corpse *candidate*, not a confirmed Spirit Offering target.
#[derive(Debug, Clone)]
pub struct NearbyCorpse {
    /// Squared grid distance, identical scale to nearby monster rules.
    pub distance_squared: f32,
}

#[derive(Debug, Clone)]
enum NearbyEntity {
    Monster(NearbyMonster),
    Corpse(NearbyCorpse),
}

#[derive(Debug, Clone, Default)]
pub struct NearbySnapshot {
    pub awake_nodes: usize,
    pub candidate_monsters: usize,
    pub nearby: Vec<NearbyMonster>,
    pub corpses: Vec<NearbyCorpse>,
    /// Wall time for the most recent full scan (not CPU time). Includes
    /// Wine/ReadProcessMemory latency; sampling requires debug --nearby or
    /// an explicitly enabled proximity-gated PoE1 utility flask.
    pub scan_wall: Duration,
}

impl NearbySnapshot {
    pub fn counts_at(&self, radius: f32) -> [usize; 4] {
        let mut counts = [0; 4];
        if radius <= 0.0 || !radius.is_finite() {
            return counts;
        }
        let distance_squared = radius * radius;
        for monster in &self.nearby {
            if monster.distance_squared < distance_squared {
                counts[monster.rarity.index()] += 1;
            }
        }
        counts
    }

    /// Counts corpse candidates from the same cached bounded entity scan.
    /// Dead monsters without the observed targetable flag are excluded.
    pub fn corpses_at(&self, radius: f32) -> usize {
        if radius <= 0.0 || !radius.is_finite() {
            return 0;
        }
        let distance_squared = radius * radius;
        self.corpses
            .iter()
            .filter(|corpse| corpse.distance_squared < distance_squared)
            .count()
    }
}

#[derive(Debug, Clone, Copy)]
struct Components {
    render: usize,
    life: usize,
    positioned: usize,
    properties: usize,
    targetable: usize,
    buffs: Option<usize>,
    has_npc: bool,
    encounter: Encounter,
}

#[derive(Debug, Clone, Copy)]
enum CachedEntity {
    Ignored,
    Monster(Components),
}

#[derive(Debug, Default)]
pub struct NearbyCache {
    player_render: Option<usize>,
    enemy_targets: Vec<(u32, usize, Components, NearbyMonster)>,
    static_entities: HashMap<(u32, usize), CachedEntity>,
    mod_definitions: HashMap<usize, MonsterMods>,
    monster_effects: MonsterEffectCache,
    last_poll: Option<Instant>,
    last_result: Option<Result<NearbySnapshot, String>>,
}

impl NearbyCache {
    pub fn clear(&mut self) {
        self.player_render = None;
        self.enemy_targets.clear();
        self.static_entities.clear();
        self.mod_definitions.clear();
        self.monster_effects.clear();
        self.last_poll = None;
        self.last_result = None;
    }

    pub fn sample(&mut self, process: &Process, probe: &Probe) -> io::Result<NearbySnapshot> {
        let now = Instant::now();
        if self
            .last_poll
            .is_some_and(|previous| now.saturating_duration_since(previous) < REFRESH_DELAY)
        {
            if let Some(previous) = &self.last_result {
                return previous.clone().map_err(invalid);
            }
        }
        self.last_poll = Some(now);
        let scan_started = Instant::now();
        let read = self
            .read_fresh(process, probe, None)
            .map(|mut result| {
                result.scan_wall = scan_started.elapsed();
                result
            })
            .map_err(|error| error.to_string());
        self.last_result = Some(read.clone());
        read.map_err(invalid)
    }

    /// Refresh effects only for the requested living-enemy scope. Ordinary nearby
    /// consumers keep the existing census and never request these full lists.
    pub(crate) fn enemy_buffs(
        &mut self,
        process: &Process,
        probe: &Probe,
        radius: u16,
        rarity: u8,
    ) -> io::Result<EnemyBuffs> {
        self.sample(process, probe)?;
        let render = self
            .player_render
            .ok_or_else(|| invalid("PoE1 player Render unavailable"))?;
        let player = read_xy(process, render)?;
        let mut result = EnemyBuffs::default();
        let mut remaining = MAX_MONSTER_EFFECTS_PER_SCAN;
        for (id, entity, components, previous) in &self.enemy_targets {
            if previous.rarity.index() < usize::from(rarity)
                || previous.distance_squared > f32::from(radius).powi(2)
            {
                continue;
            }
            if super::read_player_id(process, *entity)? != *id {
                return Err(invalid("PoE1 enemy identity changed"));
            }
            let mut names = Vec::new();
            let observed = read_nearby_entity_with_names(
                process,
                *components,
                player,
                &mut self.monster_effects,
                &mut remaining,
                Some(&mut names),
            )?;
            if super::read_player_id(process, *entity)? != *id {
                return Err(invalid("PoE1 enemy identity changed during buff read"));
            }
            if let Some(NearbyEntity::Monster(monster)) = observed {
                result.enemies.push(EnemyEffects {
                    rarity: monster.rarity.index() as u8,
                    distance_squared: monster.distance_squared,
                    names,
                });
            }
        }
        if super::read_player_id(process, probe.local_player)? != probe.player_id {
            return Err(invalid("PoE1 enemy buff reader player changed"));
        }
        Ok(result)
    }

    fn read_fresh(
        &mut self,
        process: &Process,
        probe: &Probe,
        mut debug_targets: Option<&mut Vec<diagnostics::Target>>,
    ) -> io::Result<NearbySnapshot> {
        // The caller normally samples vitals first; check player identity anyway
        // so no stale pointers are accepted across character transitions.
        if super::read_player_id(process, probe.local_player)? != probe.player_id {
            return Err(invalid("PoE1 nearby reader player changed"));
        }

        let player_render = match self.player_render {
            Some(address) => address,
            None => {
                let address = resolve_component(process, probe.local_player, "Render")
                    .ok_or_else(|| invalid("PoE1 player Render unavailable"))?;
                self.player_render = Some(address);
                address
            }
        };
        let player = read_xy(process, player_render)?;

        let map = process.read_bytes(probe.area_instance + AREA_AWAKE_ENTITIES, 16)?;
        let head = get_u64(&map, 0) as usize;
        let size = get_i32(&map, 8);
        if !(0..=MAX_MAP_NODES as i32).contains(&size) {
            return Err(invalid("awake entity count exceeds bounded reader budget"));
        }
        let mut result = NearbySnapshot::default();
        self.enemy_targets.clear();
        let mut remaining_effects = MAX_MONSTER_EFFECTS_PER_SCAN;
        if size == 0 {
            return Ok(result);
        }
        if !plausible_ptr(head) {
            return Err(invalid("PoE1 awake entity map has invalid head"));
        }
        let root = read_ptr(process, head + 8)?;
        let mut stack = vec![root];
        let mut seen = HashSet::<usize>::with_capacity((size as usize).min(128));
        while let Some(at) = stack.pop() {
            if at == head || !plausible_ptr(at) || !seen.insert(at) {
                continue;
            }
            if seen.len() > MAX_MAP_NODES {
                return Err(invalid("PoE1 entity tree exceeded traversal limit"));
            }
            let node = process.read_bytes(at, MAP_NODE_SIZE)?;
            if node[MAP_IS_NIL] != 0 {
                continue;
            }
            for offset in [0, 16] {
                let child = get_u64(&node, offset) as usize;
                if child != head && plausible_ptr(child) && !seen.contains(&child) {
                    stack.push(child);
                }
            }
            result.awake_nodes += 1;
            let id = get_u32(&node, MAP_KEY_ID);
            if id == 0 || id >= 0x4000_0000 || id == probe.player_id {
                continue;
            }
            let entity = get_u64(&node, MAP_ENTITY_PTR) as usize;
            if !plausible_ptr(entity) {
                continue;
            }
            let cache_key = (id, entity);
            let kind = match self.static_entities.get(&cache_key) {
                Some(item) => *item,
                None => {
                    let item = classify(process, entity, &mut self.mod_definitions)?;
                    if self.static_entities.len() >= MAX_STATIC_CACHE {
                        self.static_entities.clear();
                    }
                    self.static_entities.insert(cache_key, item);
                    item
                }
            };
            let CachedEntity::Monster(components) = kind else {
                continue;
            };
            // Only the read-only diagnostic path requests these targets. Normal
            // automation does no additional reads or diagnostic allocation.
            if let Some(targets) = debug_targets.as_deref_mut() {
                if process.read_i32(components.properties + MONSTER_RARITY)? == 3 {
                    targets.push(diagnostics::Target {
                        id,
                        entity,
                        components,
                    });
                }
            }
            result.candidate_monsters += 1;
            match read_nearby_entity(
                process,
                components,
                player,
                &mut self.monster_effects,
                &mut remaining_effects,
            )? {
                Some(NearbyEntity::Monster(monster)) => {
                    self.enemy_targets
                        .push((id, entity, components, monster.clone()));
                    result.nearby.push(monster);
                    if result.nearby.len() > MAX_NEARBY_MONSTERS {
                        return Err(invalid("PoE1 nearby monster count exceeds budget"));
                    }
                }
                Some(NearbyEntity::Corpse(corpse)) => {
                    result.corpses.push(corpse);
                    if result.corpses.len() > MAX_NEARBY_CORPSES {
                        return Err(invalid("PoE1 nearby corpse count exceeds budget"));
                    }
                }
                None => {}
            }
        }

        // A changing map may have been traversed partly. Never use a partial
        // result to authorize anything in the future.
        if result.awake_nodes != size as usize {
            return Err(invalid("PoE1 awake entity tree changed during scan"));
        }
        Ok(result)
    }
}

fn classify(
    process: &Process,
    entity: usize,
    definitions: &mut HashMap<usize, MonsterMods>,
) -> io::Result<CachedEntity> {
    let path = match read_metadata(process, entity) {
        Ok(path) => path,
        Err(_) => return Ok(CachedEntity::Ignored),
    };
    if !path.starts_with("Metadata/Monsters/") || is_excluded_monster_path(&path) {
        return Ok(CachedEntity::Ignored);
    }
    let Some(mut components) = find_monster_components(process, entity)? else {
        return Ok(CachedEntity::Ignored);
    };
    // GameHelper classifies pinnacle bosses by their modifiers, not their name
    // or rarity. This is sampled only once per cached entity in the area.
    let mods = read_monster_mods(process, components.properties, definitions)?;
    if is_harbinger(&path) && mods.cannot_be_damaged {
        return Ok(CachedEntity::Ignored);
    }
    components.encounter = Encounter::classify(&path, components.has_npc, mods);
    if components.buffs.is_none()
        && (components.encounter != Encounter::Ordinary
            || (process.read_i32(components.properties + MONSTER_RARITY)? == 3
                && process.read_i32(components.life + LIFE_CURRENT)? > 0))
    {
        // Do not cache an incomplete encounter classification while it spawns.
        return Err(invalid("PoE1 encounter Buffs component unavailable"));
    }
    Ok(CachedEntity::Monster(components))
}

fn read_monster_mods(
    process: &Process,
    properties: usize,
    definitions: &mut HashMap<usize, MonsterMods>,
) -> io::Result<MonsterMods> {
    let headers = process.read_bytes(
        properties + MONSTER_MODS,
        MONSTER_MOD_VECTOR_COUNT * MOD_VECTOR_STRIDE,
    )?;
    let mut result = MonsterMods::default();
    for header in headers.chunks_exact(MOD_VECTOR_STRIDE) {
        let first = get_u64(header, 0) as usize;
        let last = get_u64(header, 8) as usize;
        let count = monster_mod_count(first, last)?;
        let entries = if count == 0 {
            Vec::new()
        } else {
            process.read_bytes(first, count * MOD_STRIDE)?
        };
        for entry in entries.chunks_exact(MOD_STRIDE) {
            let row = get_u64(entry, MOD_DATA_PTR) as usize;
            if !plausible_ptr(row) {
                return Err(invalid("PoE1 monster mod definition invalid"));
            }
            if definitions.len() >= MAX_STATIC_CACHE {
                definitions.clear();
            }
            let flags = match definitions.get(&row) {
                Some(value) => *value,
                None => {
                    let name =
                        super::charge_cost::read_utf16_z(process, read_ptr(process, row)?, 128)?;
                    if name.is_empty() || name.chars().any(char::is_control) {
                        return Err(invalid("invalid PoE1 monster mod name"));
                    }
                    let flags = MonsterMods::from_name(&name);
                    definitions.insert(row, flags);
                    flags
                }
            };
            result.include(flags);
        }
    }
    Ok(result)
}

fn monster_mod_count(first: usize, last: usize) -> io::Result<usize> {
    if first == 0 && last == 0 {
        Ok(0)
    } else {
        vector_count(first, last, MOD_STRIDE, MAX_MONSTER_MODS)
    }
}

fn find_monster_components(process: &Process, entity: usize) -> io::Result<Option<Components>> {
    let details = read_ptr(process, entity + 8)?;
    let lookup = read_ptr(process, details + 0x28)?;
    let list = process.read_bytes(entity + 0x10, 16)?;
    let first = get_u64(&list, 0) as usize;
    let component_count = vector_count(first, get_u64(&list, 8) as usize, 8, MAX_COMPONENTS)?;
    let bucket = process.read_bytes(lookup + 0x28, 16)?;
    let name_first = get_u64(&bucket, 0) as usize;
    let name_count = vector_count(name_first, get_u64(&bucket, 8) as usize, 16, MAX_COMPONENTS)?;
    if component_count == 0 || name_count == 0 {
        return Ok(None);
    }
    let component_pointers = process.read_bytes(first, component_count * 8)?;
    let names = process.read_bytes(name_first, name_count * 16)?;
    let mut selected = [0usize; 7];
    let mut has_npc = false;
    for entry in names.chunks_exact(16) {
        let name_at = get_u64(entry, 0) as usize;
        let index = get_i32(entry, 8);
        if !plausible_ptr(name_at) || index < 0 || index as usize >= component_count {
            continue;
        }
        let name = match process.read_utf8_z(name_at, 32) {
            Ok(value) => value,
            Err(_) => continue,
        };
        let selected_index = match name.as_str() {
            "Render" => Some(0),
            "Life" => Some(1),
            "Positioned" => Some(2),
            "ObjectMagicProperties" => Some(3),
            "Targetable" => Some(4),
            "Stats" => Some(5),
            "Buffs" => Some(6),
            "NPC" => {
                has_npc = plausible_ptr(get_u64(&component_pointers, index as usize * 8) as usize);
                None
            }
            _ => None,
        };
        if let Some(idx) = selected_index {
            let address = get_u64(&component_pointers, index as usize * 8) as usize;
            if plausible_ptr(address) {
                selected[idx] = address;
            }
        }
    }
    if selected[..6].contains(&0) {
        return Ok(None);
    }
    Ok(Some(Components {
        render: selected[0],
        life: selected[1],
        positioned: selected[2],
        properties: selected[3],
        targetable: selected[4],
        buffs: (selected[6] != 0).then_some(selected[6]),
        has_npc,
        encounter: Encounter::Ordinary,
    }))
}

fn vector_count(first: usize, last: usize, stride: usize, limit: usize) -> io::Result<usize> {
    if !plausible_ptr(first) || last < first || (last - first) % stride != 0 {
        return Err(invalid("invalid PoE1 monster component vector"));
    }
    let count = (last - first) / stride;
    if count > limit {
        return Err(invalid("too many PoE1 monster components"));
    }
    Ok(count)
}

fn read_nearby_entity(
    process: &Process,
    components: Components,
    player: (f32, f32),
    effects: &mut MonsterEffectCache,
    remaining_effects: &mut usize,
) -> io::Result<Option<NearbyEntity>> {
    read_nearby_entity_with_names(
        process,
        components,
        player,
        effects,
        remaining_effects,
        None,
    )
}

fn read_nearby_entity_with_names(
    process: &Process,
    components: Components,
    player: (f32, f32),
    effects: &mut MonsterEffectCache,
    remaining_effects: &mut usize,
    names: Option<&mut Vec<String>>,
) -> io::Result<Option<NearbyEntity>> {
    let current_life = process.read_i32(components.life + LIFE_CURRENT)?;
    if current_life < 0 {
        return Ok(None);
    }
    let reaction = process.read_bytes(components.positioned + POSITIONED_REACTION, 1)?[0];
    let targetable = process.read_i32(components.targetable + TARGETABLE_FLAG)? as u32;
    if reaction & 0x7f == 1 || targetable & 1 == 0 {
        return Ok(None);
    }
    // A zero-Life targetable hostile monster is a candidate for corpse skills.
    // TargetTypes=Corpse is a SKILL target filter, not an entity-memory field;
    // this heuristic needs live verification (shattered/consumed bodies differ).
    let rarity = if current_life > 0 {
        Rarity::parse(process.read_i32(components.properties + MONSTER_RARITY)?)
    } else {
        None
    };
    if current_life > 0 && rarity.is_none() {
        return Ok(None);
    }
    let (x, y) = read_xy(process, components.render)?;
    let dx = (x - player.0) / WORLD_TO_GRID;
    let dy = (y - player.1) / WORLD_TO_GRID;
    let squared = dx * dx + dy * dy;
    let candidate = classify_nearby(current_life, rarity, squared);
    if matches!(candidate, Some(NearbyEntity::Monster(_)))
        && (names.is_some()
            || components.encounter != Encounter::Ordinary
            || matches!(rarity, Some(Rarity::Rare | Rarity::Unique)))
    {
        let observed = match components.buffs {
            Some(at) => match names {
                Some(names) => {
                    effects.sample_with_names(process, at, remaining_effects, Some(names))?
                }
                None => effects.sample(process, at, remaining_effects)?,
            },
            None if names.is_some() || rarity == Some(Rarity::Unique) => {
                return Err(invalid("PoE1 boss Buffs component unavailable"));
            }
            None => MonsterEffects::default(),
        };
        return Ok(filter_encounter(candidate, components.encounter, observed));
    }
    Ok(candidate)
}

fn filter_encounter(
    candidate: Option<NearbyEntity>,
    encounter: Encounter,
    effects: MonsterEffects,
) -> Option<NearbyEntity> {
    if let Some(NearbyEntity::Monster(monster)) = &candidate {
        if !encounter.allows(effects, monster.rarity == Rarity::Unique) {
            return None;
        }
    }
    candidate
}

/// Pure final classification keeps the existing living-monster counts separate
/// from dead, targetable corpse candidates.
fn classify_nearby(life: i32, rarity: Option<Rarity>, squared: f32) -> Option<NearbyEntity> {
    if !squared.is_finite() || squared > MAX_GRID_DISTANCE * MAX_GRID_DISTANCE {
        return None;
    }
    match life {
        0 => Some(NearbyEntity::Corpse(NearbyCorpse {
            distance_squared: squared,
        })),
        1.. => rarity.map(|rarity| {
            NearbyEntity::Monster(NearbyMonster {
                rarity,
                distance_squared: squared,
            })
        }),
        _ => None,
    }
}

pub(super) fn grid_position(process: &Process, entity: usize) -> io::Result<[f32; 2]> {
    let render = resolve_component(process, entity, "Render")
        .ok_or_else(|| invalid("PoE1 entity Render unavailable"))?;
    let (x, y) = read_xy(process, render)?;
    Ok([x / WORLD_TO_GRID, y / WORLD_TO_GRID])
}

fn read_xy(process: &Process, render: usize) -> io::Result<(f32, f32)> {
    let values = process.read_bytes(render + RENDER_POSITION, 8)?;
    let x = f32::from_le_bytes(values[0..4].try_into().expect("x"));
    let y = f32::from_le_bytes(values[4..8].try_into().expect("y"));
    if !x.is_finite() || !y.is_finite() || x.abs() > 100_000_000.0 || y.abs() > 100_000_000.0 {
        return Err(invalid("implausible monster or player position"));
    }
    Ok((x, y))
}

fn get_u64(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("bounded u64"))
}
fn get_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("bounded u32"))
}
fn get_i32(bytes: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(bytes[at..at + 4].try_into().expect("bounded i32"))
}

#[cfg(test)]
mod tests;
