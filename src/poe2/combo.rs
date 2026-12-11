//! Read the player Combo tracker and the selected skill's computed requirements.
use std::io;

use crate::process::Process;

use super::memory::{invalid, u64_at, valid_ptr, vector};
use super::offsets::{combo::*, skills::SKILL_RUNTIME_ID};
use super::skills::Skill;
use super::Probe;

pub(crate) struct Combo {
    pub current: Option<u16>,
    pub required: Result<Option<u16>, String>,
}

const MAX_RECORDS: usize = 256;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counter {
    points: u16,
    additional_required: u16,
}

pub(super) fn read_combo(
    process: &Process,
    probe: &Probe,
    skill: &Skill,
    properties: io::Result<[i32; 4]>,
) -> io::Result<Combo> {
    let (flagged, requirement, difficulty) = match &properties {
        Ok([flag, requirement, difficulty, _]) => {
            (*flag != 0 || *requirement > 0, *requirement, *difficulty)
        }
        Err(error) => {
            if !probe.data.trackers.known(super::trackers::Kind::Combo) {
                return Err(io::Error::new(error.kind(), error.to_string()));
            }
            (false, 0, 0)
        }
    };
    if !flagged && properties.is_ok() {
        return Ok(Combo {
            current: None,
            required: Ok(None),
        });
    }
    // A previously identified tracker still supplies points if requirement
    // metadata is temporarily unavailable; the requirement remains unavailable.
    let counter = player_counter(process, probe, skill)?;
    if !flagged && counter.is_none() {
        properties?;
        return Ok(Combo {
            current: None,
            required: Ok(None),
        });
    }

    let counter = counter.unwrap_or_default();
    let required = properties
        .and_then(|_| {
            effective_requirement(requirement, counter.additional_required, difficulty)
                .map(Some)
                .ok_or_else(|| invalid("skill stats did not yield a positive Combo requirement"))
        })
        .map_err(|error| error.to_string());
    Ok(Combo {
        current: Some(counter.points),
        required,
    })
}

fn read_counter(process: &Process, tracker: usize, skill: &Skill) -> io::Result<Option<Counter>> {
    let entries = vector(
        process,
        tracker + TRACKER_SKILLS,
        TRACKER_SKILL_STRIDE,
        MAX_RECORDS,
    )?;
    counter_for_skill(&entries, skill.runtime_id, |address, lifetime| {
        if !valid_ptr(address) || !valid_ptr(lifetime) || process.read_i32(lifetime + 8)? <= 0 {
            return Ok(None);
        }
        if address != skill.address {
            return Ok(None);
        }
        process
            .read_exact::<4>(address + SKILL_RUNTIME_ID)
            .map(|id| Some(u32::from_le_bytes(id)))
    })
}

fn player_counter(process: &Process, probe: &Probe, skill: &Skill) -> io::Result<Option<Counter>> {
    let selected =
        probe
            .data
            .trackers
            .select(process, probe, super::trackers::Kind::Combo, |address| {
                read_counter(process, address, skill).map(|counter| counter.is_some())
            })?;
    let counter = selected
        .address
        .map(|address| read_counter(process, address, skill))
        .transpose()?
        .flatten();
    selected.verify(process, probe.local_player)?;
    Ok(counter)
}

fn counter_for_skill(
    entries: &[u8],
    runtime_id: u32,
    mut resolve_id: impl FnMut(usize, usize) -> io::Result<Option<u32>>,
) -> io::Result<Option<Counter>> {
    let mut selected = None;
    for entry in entries.chunks_exact(TRACKER_SKILL_STRIDE) {
        if resolve_id(u64_at(entry, 0) as usize, u64_at(entry, 8) as usize)? != Some(runtime_id) {
            continue;
        }
        let counter = Counter {
            points: u16_at(entry, POINTS),
            additional_required: u16_at(entry, ADDITIONAL_REQUIRED),
        };
        if selected.replace(counter).is_some() {
            return Err(invalid(
                "PoE2 Combo has multiple entries for the selected skill",
            ));
        }
    }
    Ok(selected)
}

fn effective_requirement(base: i32, additional: u16, difficulty_percent: i32) -> Option<u16> {
    if base <= 0 {
        return None;
    }
    let scaled =
        (i64::from(base) + i64::from(additional)) * (100 + i64::from(difficulty_percent)) / 100;
    u16::try_from(scaled).ok().filter(|&points| points > 0)
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracker_matches_the_full_weapon_set_skill_id_and_reads_zero() {
        fn entry(id: u32, points: u16) -> [u8; TRACKER_SKILL_STRIDE] {
            let mut record = [0; TRACKER_SKILL_STRIDE];
            record[..8].copy_from_slice(&u64::from(id).to_le_bytes());
            record[POINTS..POINTS + 2].copy_from_slice(&points.to_le_bytes());
            record
        }
        let set_one = 0x8502_0040;
        let set_two = 0x8502_0041;
        let records = [entry(set_one, 6), entry(set_two, 0)].concat();
        let by_id = |address, _| Ok(Some(address as u32));
        assert_eq!(
            counter_for_skill(&records, set_one, by_id)
                .unwrap()
                .unwrap()
                .points,
            6
        );
        assert_eq!(
            counter_for_skill(&records, set_two, by_id)
                .unwrap()
                .unwrap()
                .points,
            0
        );
        assert_eq!(counter_for_skill(&[], set_two, by_id).unwrap(), None);
        assert!(counter_for_skill(
            &[entry(set_one, 6), entry(set_one, 7)].concat(),
            set_one,
            by_id
        )
        .is_err());
    }

    #[test]
    fn skill_stats_use_overrides_before_computed_values() {
        use super::super::offsets::skill_stats::*;
        use super::super::stats::merge_skill_stats;
        const IS_COMBO_SKILL: u32 = 103;
        const REQUIRED_COMBO: u32 = 28;
        const CONDITIONAL_DIFFICULTY: u32 = 92;
        const WARD_COST: u32 = 512;
        let keys = [
            IS_COMBO_SKILL,
            REQUIRED_COMBO,
            CONDITIONAL_DIFFICULTY,
            WARD_COST,
        ];
        fn record<const STRIDE: usize>(key: u32, value: i32, offset: usize) -> [u8; STRIDE] {
            let mut record = [0; STRIDE];
            record[..4].copy_from_slice(&key.to_le_bytes());
            record[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            record
        }
        let mut values = [None; 4];
        let overrides = [
            record::<OVERRIDE_STRIDE>(CONDITIONAL_DIFFICULTY, 0, OVERRIDE_VALUE),
            record::<OVERRIDE_STRIDE>(WARD_COST, 17, OVERRIDE_VALUE),
        ]
        .concat();
        merge_skill_stats(
            &mut values,
            &keys,
            &overrides,
            OVERRIDE_STRIDE,
            OVERRIDE_VALUE,
            |_| Ok(true),
        )
        .unwrap();
        let computed = [
            record::<COMPUTED_STRIDE>(REQUIRED_COMBO, 8, COMPUTED_VALUE),
            record::<COMPUTED_STRIDE>(CONDITIONAL_DIFFICULTY, -20, COMPUTED_VALUE),
            record::<COMPUTED_STRIDE>(IS_COMBO_SKILL, 1, COMPUTED_VALUE),
            record::<COMPUTED_STRIDE>(WARD_COST, 21, COMPUTED_VALUE),
        ]
        .concat();
        merge_skill_stats(
            &mut values,
            &keys,
            &computed,
            COMPUTED_STRIDE,
            COMPUTED_VALUE,
            |key| Ok(key != IS_COMBO_SKILL),
        )
        .unwrap();
        assert_eq!(values, [None, Some(8), Some(0), Some(17)]);
        assert_eq!(effective_requirement(values[1].unwrap(), 2, -20), Some(8));
        assert_eq!(effective_requirement(0, 2, 0), None);
    }
}
