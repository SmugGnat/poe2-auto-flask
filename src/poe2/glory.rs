//! Read PoE2's per-skill Glory counters on demand.
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

use crate::process::Process;

use super::memory::{invalid, u32_at};
use super::offsets::glory::*;
use super::reader::with_player;
use super::skills::Skills;
use super::stats::skill_values;
use super::trackers::Kind;
use super::Probe;

const MAX_RECORDS: usize = 256;

pub(crate) struct Glory {
    records: BTreeMap<u32, u32>,
}

pub(crate) struct Counter {
    pub current: u32,
    pub required: u32,
}

impl Glory {
    pub(crate) fn read(process: &Process, probe: &Probe, skills: &Skills) -> io::Result<Self> {
        with_player(process, probe, || {
            let mut eligible = BTreeSet::new();
            if !probe.data.trackers.known(Kind::Glory) {
                let keys = probe.data.glory(process, probe.local_player)?;
                for skill in &skills.entries {
                    let [base, required] = skill_values(process, skill.address, keys)?;
                    if base > 0 || required > 0 {
                        eligible.insert(skill.runtime_id);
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
                .select(process, probe, Kind::Glory, |address| {
                    let head = process.read_u64(address + TRACKER_RECORDS)? as usize;
                    Ok(read_records(process, head)?
                        .keys()
                        .any(|id| eligible.contains(id)))
                })?;
            let records = if let Some(tracker) = selected.address {
                let head = process.read_u64(tracker + TRACKER_RECORDS)? as usize;
                let records = read_records(process, head)?;
                if process.read_u64(tracker + TRACKER_RECORDS)? as usize != head {
                    return Err(invalid("PoE2 Glory tracker changed during read"));
                }
                records
            } else {
                BTreeMap::new()
            };
            selected.verify(process, probe.local_player)?;
            Ok(Self { records })
        })
    }

    pub(crate) fn counter(
        &self,
        process: &Process,
        probe: &Probe,
        skills: &Skills,
        id: &str,
    ) -> io::Result<Option<Counter>> {
        let skill = skills
            .find(id)
            .ok()
            .flatten()
            .ok_or_else(|| invalid("PoE2 Glory skill is unavailable or ambiguous"))?;
        let [base, required] = skill_values(
            process,
            skill.address,
            probe.data.glory(process, probe.local_player)?,
        )?;
        if base <= 0 && required <= 0 {
            return Ok(None);
        }
        let required =
            u32::try_from(required).map_err(|_| invalid("PoE2 Glory requirement is invalid"))?;
        Ok(Some(Counter {
            // An eligible skill starts at zero before its first tracker record.
            current: self.records.get(&skill.runtime_id).copied().unwrap_or(0),
            required,
        }))
    }

    pub(crate) fn names(
        &self,
        process: &Process,
        probe: &Probe,
        skills: &Skills,
    ) -> io::Result<Vec<String>> {
        let keys = probe.data.glory(process, probe.local_player)?;
        let mut names = BTreeSet::new();
        for skill in &skills.entries {
            let [base, required] = skill_values(process, skill.address, keys)?;
            if base > 0 || required > 0 {
                names.insert(skill.preferred_id().to_owned());
            }
        }
        Ok(names.into_iter().collect())
    }
}

fn read_records(process: &Process, head: usize) -> io::Result<BTreeMap<u32, u32>> {
    let mut records = BTreeMap::new();
    for bytes in super::memory::tree_records::<RECORD_READ_LEN>(process, head, MAX_RECORDS)? {
        let id = u32_at(&bytes, TREE_SKILL_ID);
        // The client's counter getter converts stored hundredths to whole Glory.
        let points = u32_at(&bytes, POINTS) / POINTS_SCALE;
        if records.insert(id, points).is_some() {
            return Err(invalid("PoE2 Glory has duplicate skill records"));
        }
    }
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pointer(data: &mut [u8], offset: usize, value: usize) {
        data[offset..offset + 8].copy_from_slice(&(value as u64).to_le_bytes());
    }

    #[test]
    fn glory_tree_keeps_weapon_sets_separate_and_converts_client_units() {
        let process = Process::current_for_tests().unwrap();
        let mut head = [0u8; RECORD_READ_LEN];
        let mut first = [0u8; RECORD_READ_LEN];
        let mut second = [0u8; RECORD_READ_LEN];
        head[TREE_NIL] = 1;
        let sentinel = head.as_ptr() as usize;
        pointer(&mut head, TREE_ROOT, first.as_ptr() as usize);
        pointer(&mut first, TREE_LEFT, sentinel);
        pointer(&mut first, TREE_RIGHT, second.as_ptr() as usize);
        pointer(&mut second, TREE_LEFT, sentinel);
        pointer(&mut second, TREE_RIGHT, sentinel);
        for (data, id, raw) in [
            (&mut first, 0x8508_1040u32, 19_920u32),
            (&mut second, 0x8508_1041, 0),
        ] {
            data[TREE_SKILL_ID..TREE_SKILL_ID + 4].copy_from_slice(&id.to_le_bytes());
            data[POINTS..POINTS + 4].copy_from_slice(&raw.to_le_bytes());
        }
        std::hint::black_box((&head, &first, &second));
        assert_eq!(
            read_records(&process, sentinel).unwrap(),
            BTreeMap::from([(0x8508_1040, 199), (0x8508_1041, 0)])
        );

        let first_address = first.as_ptr() as usize;
        pointer(&mut first, TREE_RIGHT, first_address);
        std::hint::black_box(&first);
        assert!(read_records(&process, sentinel).is_err());
        pointer(&mut head, TREE_ROOT, sentinel);
        std::hint::black_box(&head);
        assert!(read_records(&process, sentinel).unwrap().is_empty());
        assert!(read_records(&process, 0).is_err());
    }
}
