//! On-demand PoE2 magazine counts from the player's ammunition tracker.
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

use crate::process::Process;

use super::memory::{invalid, u32_at};
use super::offsets::ammo::*;
use super::reader::with_player;
use super::skills::{Skill, Skills};
use super::stats::skill_values;
use super::trackers::Kind;
use super::Probe;

const MAX_RECORDS: usize = 256;

pub(crate) struct Ammunition {
    records: BTreeMap<u32, Option<u32>>,
}

impl Ammunition {
    pub(crate) fn read(process: &Process, probe: &Probe, skills: &Skills) -> io::Result<Self> {
        with_player(process, probe, || {
            let mut eligible = BTreeSet::new();
            if !probe.data.trackers.known(Kind::Ammo) {
                let keys = probe.data.ammo(process, probe.local_player)?;
                for skill in &skills.entries {
                    let values = skill_values(process, skill.address, keys)?;
                    if values[0] != 0 {
                        eligible.insert(paired_skill(process, probe, skills, skill, values)?);
                    }
                }
                if eligible.is_empty() {
                    return Ok(Self {
                        records: BTreeMap::new(),
                    });
                }
            }
            let selected = probe
                .data
                .trackers
                .select(process, probe, Kind::Ammo, |address| {
                    let head = process.read_u64(address + TRACKER_RECORDS)? as usize;
                    let records = read_records(process, head)?;
                    Ok(records
                        .iter()
                        .any(|(id, value)| eligible.contains(id) && value.is_some()))
                })?;
            let records = if let Some(tracker) = selected.address {
                let head = process.read_u64(tracker + TRACKER_RECORDS)? as usize;
                let records = read_records(process, head)?;
                if process.read_u64(tracker + TRACKER_RECORDS)? as usize != head {
                    return Err(invalid("PoE2 ammo tracker changed during read"));
                }
                records
            } else {
                BTreeMap::new()
            };
            selected.verify(process, probe.local_player)?;
            Ok(Self { records })
        })
    }

    pub(crate) fn remaining(
        &self,
        process: &Process,
        probe: &Probe,
        skills: &Skills,
        id: &str,
    ) -> io::Result<Option<u32>> {
        let selected = skills
            .find(id)
            .ok()
            .flatten()
            .ok_or_else(|| invalid("PoE2 ammo skill is unavailable or ambiguous"))?;
        if let Some(&value) = self.records.get(&selected.runtime_id) {
            return Ok(value);
        }
        let properties = skill_values(
            process,
            selected.address,
            probe.data.ammo(process, probe.local_player)?,
        )?;
        if properties[0] != 0 {
            let target = paired_skill(process, probe, skills, selected, properties)?;
            return Ok(self.records.get(&target).copied().unwrap_or(Some(0)));
        }
        // A firing skill can have an empty magazine before its tracker record exists.
        for skill in &skills.entries {
            let properties = skill_values(
                process,
                skill.address,
                probe.data.ammo(process, probe.local_player)?,
            )?;
            if properties[0] != 0
                && paired_skill(process, probe, skills, skill, properties)? == selected.runtime_id
            {
                return Ok(Some(0));
            }
        }
        Ok(None)
    }

    pub(crate) fn names(
        &self,
        process: &Process,
        probe: &Probe,
        skills: &Skills,
    ) -> io::Result<Vec<String>> {
        let mut ids: BTreeSet<_> = self.records.keys().copied().collect();
        let keys = probe.data.ammo(process, probe.local_player)?;
        for skill in &skills.entries {
            let properties = skill_values(process, skill.address, keys)?;
            if properties[0] != 0 {
                ids.insert(paired_skill(process, probe, skills, skill, properties)?);
            }
        }
        Ok(skills
            .entries
            .iter()
            .filter(|skill| ids.contains(&skill.runtime_id))
            .map(|skill| skill.preferred_id().to_owned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect())
    }
}

fn read_records(process: &Process, head: usize) -> io::Result<BTreeMap<u32, Option<u32>>> {
    let mut records = BTreeMap::new();
    for bytes in super::memory::tree_records::<RECORD_READ_LEN>(process, head, MAX_RECORDS)? {
        let id = u32_at(&bytes, TREE_SKILL_ID);
        let raw = u32_at(&bytes, REMAINING);
        let value = (raw <= u16::MAX as u32).then_some(raw);
        if records.insert(id, value).is_some() {
            return Err(invalid("PoE2 ammo has duplicate skill records"));
        }
    }
    Ok(records)
}

fn paired_skill(
    process: &Process,
    probe: &Probe,
    skills: &Skills,
    ammo: &Skill,
    properties: [i32; 4],
) -> io::Result<u32> {
    let [_, _, pairing, default_attack] = properties;
    if pairing != 0 {
        let keys = probe.data.ammo(process, probe.local_player)?;
        let mut found = None;
        for candidate in &skills.entries {
            if candidate.runtime_id == ammo.runtime_id
                || candidate.runtime_id as u8 != ammo.runtime_id as u8
            {
                continue;
            }
            let values = skill_values(process, candidate.address, keys)?;
            if values[2] == pairing && found.replace(candidate.runtime_id).is_some() {
                return Err(invalid("PoE2 ammo pairing is ambiguous"));
            }
        }
        return found.ok_or_else(|| invalid("PoE2 ammo firing skill is unavailable"));
    }
    let target = paired_equipment_id(ammo.runtime_id, default_attack != 0)
        .ok_or_else(|| invalid("PoE2 ammo source encoding is unavailable"))?;
    skills
        .entries
        .iter()
        .any(|skill| skill.runtime_id == target)
        .then_some(target)
        .ok_or_else(|| invalid("PoE2 ammo firing skill is unavailable"))
}

fn paired_equipment_id(id: u32, default_attack: bool) -> Option<u32> {
    if id & SOURCE_KIND_MASK != EQUIPMENT_SOURCE {
        return None;
    }
    if default_attack {
        return Some(id & !(SUBSKILL_MASK << SUBSKILL_SHIFT));
    }
    let subskill = ((id >> SUBSKILL_SHIFT) & SUBSKILL_MASK) + 1;
    Some(
        (id & (SOURCE_KIND_MASK | SOURCE_GROUP_MASK | SOURCE_VARIANT_MASK | SOURCE_SLOT_MASK))
            | subskill << SUBSKILL_SHIFT,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ammo_tree_keeps_zero_records_and_rejects_cycles() {
        let process = Process::current_for_tests().unwrap();
        let mut head = [0u8; RECORD_READ_LEN];
        let mut entry = [0u8; RECORD_READ_LEN];
        let sentinel = head.as_ptr() as usize;
        let address = entry.as_ptr() as usize;
        head[TREE_NIL] = 1;
        head[TREE_ROOT..TREE_ROOT + 8].copy_from_slice(&(address as u64).to_le_bytes());
        for field in [TREE_LEFT, TREE_RIGHT] {
            entry[field..field + 8].copy_from_slice(&(sentinel as u64).to_le_bytes());
        }
        entry[TREE_SKILL_ID..TREE_SKILL_ID + 4].copy_from_slice(&123u32.to_le_bytes());
        assert_eq!(
            read_records(&process, sentinel).unwrap().get(&123),
            Some(&Some(0))
        );
        entry[REMAINING..REMAINING + 4].copy_from_slice(&17u32.to_le_bytes());
        assert_eq!(
            read_records(&process, sentinel).unwrap().get(&123),
            Some(&Some(17))
        );
        entry[TREE_RIGHT..TREE_RIGHT + 8].copy_from_slice(&(address as u64).to_le_bytes());
        assert!(read_records(&process, sentinel).is_err());
        std::hint::black_box((&head, &entry));
    }

    #[test]
    fn ammo_pairing_preserves_equipment_and_weapon_set_bits() {
        assert_eq!(paired_equipment_id(0x8040_1040, true), Some(0x8040_0040));
        assert_eq!(paired_equipment_id(0x8506_0041, false), Some(0x8506_1041));
        assert_eq!(paired_equipment_id(0x8506_1040, false), Some(0x8506_2040));
        assert_eq!(paired_equipment_id(0x4000_0000, false), None);
    }
}
