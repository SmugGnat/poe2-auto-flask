//! Optional per-skill counters and costs used by diagnostics and rule conditions.
use std::io;

use crate::process::Process;

use super::{
    memory::{invalid, u32_at},
    offsets::skills::SKILL_RUNTIME_ID,
    reader::with_player,
    skills::{Skill, Skills},
    Probe,
};

pub(crate) struct SkillRequirements {
    pub combo: Result<super::combo::Combo, String>,
    pub ward_cost: Result<u32, String>,
}

pub(crate) fn read(
    process: &Process,
    probe: &Probe,
    skills: &Skills,
    name: &str,
) -> io::Result<SkillRequirements> {
    with_player(process, probe, || {
        let skill = skills
            .find(name)
            .ok()
            .flatten()
            .ok_or_else(|| invalid("PoE2 skill unavailable or ambiguous"))?;
        let result = read_skill(process, probe, skill);
        if u32_at(
            &process.read_exact::<4>(skill.address + SKILL_RUNTIME_ID)?,
            0,
        ) != skill.runtime_id
        {
            return Err(invalid("PoE2 skill changed during requirements read"));
        }
        Ok(result)
    })
}

fn read_skill(process: &Process, probe: &Probe, skill: &Skill) -> SkillRequirements {
    let properties = probe
        .data
        .requirements(process, probe.local_player)
        .and_then(|keys| super::stats::skill_values(process, skill.address, keys));
    let ward_cost = match &properties {
        Ok([_, _, _, cost]) => u32::try_from(*cost).map_err(|_| "PoE2 Ward cost is invalid".into()),
        Err(error) => Err(error.to_string()),
    };
    let combo = super::combo::read_combo(process, probe, skill, properties)
        .map_err(|error| error.to_string());
    SkillRequirements { combo, ward_cost }
}
