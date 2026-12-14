//! Bounded reads of the local player’s living deployed entities.
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;

use crate::entity::resolve_component;
use crate::process::Process;

use super::buffs::BoneOfferingEffects;
use super::offsets::nearby::{
    AREA_AWAKE_ENTITIES, LIFE_CURRENT, MAP_ENTITY_PTR, MAP_IS_NIL, MAP_KEY_ID, MAP_NODE_SIZE,
};
use super::offsets::{ACTOR_DEPLOYED_ENTITIES, ENTITY_ID};
use super::{invalid, plausible_ptr, read_ptr, sample_vitals, Probe};

const DEPLOYED_STRIDE: usize = 12;
const MAX_DEPLOYED: usize = 128;
const MAX_TREE_DEPTH: usize = 64;
const MAX_EFFECTS: usize = 1024;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Deployment {
    pub source: u16,
    pub kind: u16,
}

impl Deployment {
    fn read(record: &[u8]) -> Self {
        Self {
            source: u16::from_le_bytes([record[4], record[5]]),
            kind: u16::from_le_bytes([record[8], record[9]]),
        }
    }
}

pub(super) fn bone_offering_active(
    process: &Process,
    probe: &Probe,
    effects: &mut BoneOfferingEffects,
) -> io::Result<bool> {
    let mut remaining = MAX_EFFECTS;
    visit_living(process, probe, None, true, |entity| {
        let buffs = living_buffs(process, entity)?;
        effects.contains(process, buffs, &mut remaining)
    })
}

#[derive(Default)]
pub(crate) struct OwnedEntities {
    pub count: usize,
    pub buffs: BTreeSet<String>,
    pub buff_counts: BTreeMap<String, usize>,
}

#[derive(Clone, Copy)]
pub(crate) enum OwnedBuffRead {
    Skip,
    Names,
    Counts,
}

pub(super) fn sample_owned(
    process: &Process,
    probe: &Probe,
    buffs: OwnedBuffRead,
    sources: Option<&[u16]>,
) -> io::Result<OwnedEntities> {
    let mut data = OwnedEntities::default();
    let mut remaining = MAX_EFFECTS;
    let mut definitions = HashMap::new();
    visit_living(process, probe, sources, true, |entity| {
        data.count += 1;
        if !matches!(buffs, OwnedBuffRead::Skip) {
            let mut entity_names = BTreeSet::new();
            let names = if matches!(buffs, OwnedBuffRead::Counts) {
                &mut entity_names
            } else {
                &mut data.buffs
            };
            super::buffs::collect_deployed_names(
                process,
                living_buffs(process, entity)?,
                &mut remaining,
                &mut definitions,
                names,
            )?;
            for name in entity_names {
                *data.buff_counts.entry(name).or_default() += 1;
            }
        }
        Ok(false)
    })?;
    if matches!(buffs, OwnedBuffRead::Counts) {
        data.buffs = data.buff_counts.keys().cloned().collect();
    }
    Ok(data)
}

/// Positions are read only for distance-filtered conditions.
pub(super) fn owned_distances(
    process: &Process,
    probe: &Probe,
    sources: Option<&[u16]>,
) -> io::Result<Vec<f32>> {
    let mut distances = Vec::new();
    let mut center = None;
    visit_living(process, probe, sources, false, |entity| {
        if center.is_none() {
            center = Some(super::nearby::grid_position(process, probe.local_player)?);
        }
        let [px, py] = center.expect("initialized player position");
        let [x, y] = super::nearby::grid_position(process, entity)?;
        distances.push((x - px).powi(2) + (y - py).powi(2));
        Ok(false)
    })?;
    Ok(distances)
}

pub(super) fn deployment_counts(
    process: &Process,
    probe: &Probe,
) -> io::Result<BTreeMap<Deployment, usize>> {
    let list = DeploymentList::read(process, probe)?;
    let mut counts = BTreeMap::new();
    for record in list.records.chunks_exact(DEPLOYED_STRIDE) {
        deployed_id(record, probe)?;
        *counts.entry(Deployment::read(record)).or_default() += 1;
    }
    list.verify(process, probe)?;
    Ok(counts)
}

struct DeploymentList {
    at: usize,
    header: Vec<u8>,
    first: usize,
    records: Vec<u8>,
}

impl DeploymentList {
    fn read(process: &Process, probe: &Probe) -> io::Result<Self> {
        let actor = resolve_component(process, probe.local_player, "Actor")
            .ok_or_else(|| invalid("PoE1 player Actor unavailable for deployed entities"))?;
        let at = actor + ACTOR_DEPLOYED_ENTITIES;
        let header = process.read_bytes(at, 16)?;
        let first = pointer_at(&header, 0);
        let count = deployed_count(first, pointer_at(&header, 8))?;
        let records = if count == 0 {
            Vec::new()
        } else {
            process.read_bytes(first, count * DEPLOYED_STRIDE)?
        };
        Ok(Self {
            at,
            header,
            first,
            records,
        })
    }

    fn verify(&self, process: &Process, probe: &Probe) -> io::Result<()> {
        if process.read_bytes(self.at, 16)? != self.header
            || (!self.records.is_empty()
                && process.read_bytes(self.first, self.records.len())? != self.records)
        {
            return Err(invalid("PoE1 deployment list changed during read"));
        }
        sample_vitals(process, probe)?;
        Ok(())
    }
}

fn living_buffs(process: &Process, entity: usize) -> io::Result<usize> {
    resolve_component(process, entity, "Buffs")
        .ok_or_else(|| invalid("PoE1 living deployed entity Buffs unavailable"))
}

fn visit_living(
    process: &Process,
    probe: &Probe,
    sources: Option<&[u16]>,
    require_present: bool,
    mut visit: impl FnMut(usize) -> io::Result<bool>,
) -> io::Result<bool> {
    let list = DeploymentList::read(process, probe)?;
    if list.records.is_empty() {
        list.verify(process, probe)?;
        return Ok(false);
    }
    let map = probe.area_instance + AREA_AWAKE_ENTITIES;
    let head = read_ptr(process, map)?;
    let root = read_ptr(process, head + 8)?;
    for record in list.records.chunks_exact(DEPLOYED_STRIDE) {
        let id = deployed_id(record, probe)?;
        if sources.is_some_and(|sources| !sources.contains(&Deployment::read(record).source)) {
            continue;
        }
        let Some(entity) = find_entity(process, head, root, id)? else {
            if require_present && sources.is_some() {
                return Err(invalid(
                    "PoE1 matching deployment is outside the awake entity list",
                ));
            }
            continue;
        };
        if process.read_i32(entity + ENTITY_ID)? as u32 != id {
            return Err(invalid("PoE1 deployed entity identity mismatch"));
        }
        let Some(life) = resolve_component(process, entity, "Life") else {
            // The deployment list includes nonliving objects, such as mines.
            continue;
        };
        if process.read_i32(life + LIFE_CURRENT)? > 0 {
            if visit(entity)? {
                return Ok(true);
            }
            if process.read_i32(entity + ENTITY_ID)? as u32 != id {
                return Err(invalid(
                    "PoE1 deployed entity changed during deployed entity read",
                ));
            }
        }
    }
    if read_ptr(process, map)? != head || read_ptr(process, head + 8)? != root {
        return Err(invalid(
            "PoE1 entity list changed during deployed entity read",
        ));
    }
    list.verify(process, probe)?;
    Ok(false)
}

fn deployed_id(record: &[u8], probe: &Probe) -> io::Result<u32> {
    let id = id_at(record, 0);
    if id == 0 || id >= 0x4000_0000 || id == probe.player_id {
        return Err(invalid("PoE1 deployed entity ID invalid"));
    }
    Ok(id)
}

fn deployed_count(first: usize, last: usize) -> io::Result<usize> {
    if first == 0 && last == 0 {
        return Ok(0);
    }
    if !plausible_ptr(first) || last < first || (last - first) % DEPLOYED_STRIDE != 0 {
        return Err(invalid("PoE1 deployed entity list is malformed"));
    }
    let count = (last - first) / DEPLOYED_STRIDE;
    if count > MAX_DEPLOYED {
        return Err(invalid("PoE1 deployed entity list exceeds read limit"));
    }
    Ok(count)
}

// Use the same awake map as the corpse census, looking up only owned IDs.
fn find_entity(process: &Process, head: usize, root: usize, id: u32) -> io::Result<Option<usize>> {
    let mut at = root;
    for _ in 0..MAX_TREE_DEPTH {
        if at == head {
            return Ok(None);
        }
        let node = process.read_bytes(at, MAP_NODE_SIZE)?;
        if node[MAP_IS_NIL] != 0 {
            return Err(invalid(
                "PoE1 awake entity lookup hit an unexpected sentinel",
            ));
        }
        at = match id.cmp(&id_at(&node, MAP_KEY_ID)) {
            Ordering::Equal => {
                let entity = pointer_at(&node, MAP_ENTITY_PTR);
                if !plausible_ptr(entity) {
                    return Err(invalid("PoE1 deployed entity pointer invalid"));
                }
                return Ok(Some(entity));
            }
            Ordering::Less => pointer_at(&node, 0),
            Ordering::Greater => pointer_at(&node, 16),
        };
        if !plausible_ptr(at) {
            return Err(invalid("PoE1 awake entity lookup child invalid"));
        }
    }
    Err(invalid("PoE1 awake entity lookup exceeds depth limit"))
}

fn pointer_at(bytes: &[u8], at: usize) -> usize {
    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("pointer field")) as usize
}

fn id_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("entity ID field"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deployment_type_and_source_are_separate_from_the_entity_id() {
        let mut record = [0xff; DEPLOYED_STRIDE];
        record[..4].copy_from_slice(&762_u32.to_le_bytes());
        record[4..6].copy_from_slice(&1142_u16.to_le_bytes());
        record[8..10].copy_from_slice(&37_u16.to_le_bytes());
        assert_eq!(id_at(&record, 0), 762);
        assert_eq!(
            Deployment::read(&record),
            Deployment {
                source: 1142,
                kind: 37
            }
        );
    }

    #[test]
    fn deployed_lookup_is_bounded_and_targets_only_matching_ids() {
        let first = 0x10000;
        assert_eq!(deployed_count(0, 0).unwrap(), 0);
        assert_eq!(deployed_count(first, first + DEPLOYED_STRIDE).unwrap(), 1);
        assert!(deployed_count(first, first + DEPLOYED_STRIDE - 1).is_err());
        assert!(deployed_count(first, first + (MAX_DEPLOYED + 1) * DEPLOYED_STRIDE).is_err());

        let process = Process::current_for_tests().unwrap();
        let head = [0; MAP_NODE_SIZE];
        let head = head.as_ptr() as usize;
        let mut child = [0; MAP_NODE_SIZE];
        child[..8].copy_from_slice(&(head as u64).to_le_bytes());
        child[16..24].copy_from_slice(&(head as u64).to_le_bytes());
        child[MAP_KEY_ID..][..4].copy_from_slice(&20u32.to_le_bytes());
        child[MAP_ENTITY_PTR..][..8].copy_from_slice(&0x20000u64.to_le_bytes());
        let mut root = [0; MAP_NODE_SIZE];
        root[..8].copy_from_slice(&(head as u64).to_le_bytes());
        root[16..24].copy_from_slice(&(child.as_ptr() as u64).to_le_bytes());
        root[MAP_KEY_ID..][..4].copy_from_slice(&10u32.to_le_bytes());
        root[MAP_ENTITY_PTR..][..8].copy_from_slice(&0x10000u64.to_le_bytes());
        let root = root.as_ptr() as usize;
        assert_eq!(
            find_entity(&process, head, root, 20).unwrap(),
            Some(0x20000)
        );
        assert_eq!(find_entity(&process, head, root, 21).unwrap(), None);
    }
}
