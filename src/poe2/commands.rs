//! PoE2 player commands and cooldowns owned by their deployed entities.
use std::{collections::BTreeSet, io};

use crate::process::Process;

use super::entities::live_deployments;
use super::memory::{component, invalid, u32_at, u64_at, valid_ptr, vector};
use super::offsets::{commands::*, skills::*};
use super::reader::with_player;
use super::skills::{self, Skill};
use super::stats::skill_values;
use super::Probe;

#[derive(Default)]
pub(crate) struct CommandCooldown {
    pub ready: bool,
    pub entities: usize,
    pub blocked: usize,
    pub missing_targets: usize,
}

pub(crate) fn is_command(process: &Process, probe: &Probe, skill: &Skill) -> io::Result<bool> {
    let command = probe.data.command_flag(process, probe.local_player)?;
    skill_values(process, skill.address, [command]).map(|[value]| value != 0)
}

pub(crate) fn read(
    process: &Process,
    probe: &Probe,
    skill: &Skill,
) -> io::Result<Option<CommandCooldown>> {
    with_player(process, probe, || {
        let command = is_command(process, probe, skill)?;
        check_skill_identity(process, skill)?;
        if !command {
            return Ok(None);
        }

        let [commandable, index] = probe.data.command_properties(process, probe.local_player)?;
        let [index] = skill_values(process, skill.address, [index])?;
        let index = usize::try_from(index)
            .ok()
            .filter(|&index| index < 256)
            .ok_or_else(|| invalid("PoE2 command skill index is invalid"))?;

        let deployments = skills::deployments(process, probe)?;
        let ids = source_entities(&deployments, skill.runtime_id)
            .ok_or_else(|| invalid("PoE2 command source format is unavailable"))?;
        let blocking_buff =
            probe
                .data
                .command_blocking_buff(process, probe.local_player, skill.address)?;
        let needs_target =
            probe
                .data
                .command_needs_other_minion(process, probe.local_player, skill.address)?;
        let mut targets = None;
        let mut result = CommandCooldown::default();
        for entity in live_deployments(process, probe, &ids)? {
            if let Some(ready) =
                entity_cooldown_ready(process, entity, skill.runtime_id, commandable, index)?
            {
                if ready && needs_target && targets.is_none() {
                    targets = Some(command_targets(process, probe, &deployments)?);
                }
                let missing_target = ready && !has_command_target(targets.as_deref(), entity);
                let blocked = ready
                    && !missing_target
                    && blocking_buff
                        .map(|definition| {
                            super::buffs::entity_has_definition(process, entity, definition)
                        })
                        .transpose()?
                        .unwrap_or(false);
                result.ready |= ready && !blocked && !missing_target;
                result.blocked += usize::from(blocked);
                result.missing_targets += usize::from(missing_target);
                result.entities += 1;
            }
        }
        if skills::deployments(process, probe)? != deployments {
            return Err(invalid("PoE2 command deployments changed during read"));
        }
        check_skill_identity(process, skill)?;
        if result.entities == 0 {
            return Err(invalid("PoE2 command has no verifiable entity cooldown"));
        }
        Ok(Some(result))
    })
}

fn command_targets(process: &Process, probe: &Probe, deployments: &[u8]) -> io::Result<Vec<usize>> {
    let mut ids = BTreeSet::new();
    for row in deployments.chunks_exact(DEPLOYMENT_STRIDE) {
        let id = u32_at(row, 0);
        if (1..0x4000_0000).contains(&id)
            && probe.data.is_command_target_type(
                process,
                probe.local_player,
                u32_at(row, DEPLOYMENT_MINION_TYPE),
            )?
        {
            ids.insert(id);
        }
    }
    // The client checks another living eligible deployment here. The flat
    // target-Life threshold belongs to cast targeting, not command readiness.
    live_deployments(process, probe, &ids)
}

fn has_command_target(targets: Option<&[usize]>, commander: usize) -> bool {
    targets.is_none_or(|targets| targets.iter().any(|&entity| entity != commander))
}

fn check_skill_identity(process: &Process, skill: &Skill) -> io::Result<()> {
    let id = process.read_i32(skill.address + SKILL_RUNTIME_ID)? as u32;
    if id != skill.runtime_id {
        return Err(invalid("PoE2 command skill changed during read"));
    }
    Ok(())
}

fn source_entities(deployments: &[u8], runtime_id: u32) -> Option<BTreeSet<u32>> {
    // Commands with a subskill ID share their source group with the deployment.
    // Standalone commands can use a different source lookup through the grant.
    if runtime_id & SOURCE_SUBSKILL == 0 || runtime_id & SOURCE_GROUP == 0 {
        return None;
    }
    Some(
        deployments
            .chunks_exact(DEPLOYMENT_STRIDE)
            .filter(|row| (u32_at(row, DEPLOYMENT_SOURCE) ^ runtime_id) & SOURCE_GROUP == 0)
            .map(|row| u32_at(row, 0))
            .filter(|id| (1..0x4000_0000).contains(id))
            .collect(),
    )
}

fn entity_cooldown_ready(
    process: &Process,
    entity: usize,
    command_id: u32,
    commandable: u32,
    index: usize,
) -> io::Result<Option<bool>> {
    let actor = component(process, entity, "Actor")?;
    let active = vector(process, actor + ACTIVE_SKILLS, 16, 256)?;
    let mut skills = Vec::new();
    for row in active.chunks_exact(16) {
        let address = u64_at(row, 0) as usize;
        if !valid_ptr(address) {
            return Err(invalid("PoE2 entity skill pointer is invalid"));
        }
        let id = process.read_i32(address + SKILL_RUNTIME_ID)? as u32;
        skills.push((id, address));
    }
    let Some((skill_id, skill_address)) =
        resolve_entity_skill(&skills, command_id, index, |address| {
            skill_values(process, address, [commandable]).map(|[value]| value != 0)
        })?
    else {
        return Ok(None);
    };
    let flags = process
        .read_exact::<{ SKILL_SUPPRESSED - SKILL_ACTIVE + 1 }>(skill_address + SKILL_ACTIVE)?;
    if flags[0] == 0
        || u32_at(&flags, SKILL_INACTIVE_REASON - SKILL_ACTIVE) != 0
        || flags[SKILL_AVAILABLE - SKILL_ACTIVE] == 0
        || flags[SKILL_SUPPRESSED - SKILL_ACTIVE] != 0
    {
        return Ok(None);
    }
    let uses = skills::read_cooldowns(process, actor)?
        .get(&skill_id)
        .copied()
        .flatten()
        .ok_or_else(|| invalid("PoE2 entity skill cooldown is unavailable"))?;
    if process.read_i32(skill_address + SKILL_RUNTIME_ID)? as u32 != skill_id
        || component(process, entity, "Actor")? != actor
    {
        return Err(invalid("PoE2 command entity skill changed during read"));
    }
    Ok(Some(uses.remaining > 0))
}

fn resolve_entity_skill(
    skills: &[(u32, usize)],
    command_id: u32,
    index: usize,
    mut commandable: impl FnMut(usize) -> io::Result<bool>,
) -> io::Result<Option<(u32, usize)>> {
    if let Some(&skill) = skills.iter().find(|&&(id, _)| id == command_id) {
        return Ok(Some(skill));
    }
    let mut matches = skills
        .iter()
        .copied()
        .filter_map(|skill| match commandable(skill.1) {
            Ok(true) => Some(Ok(skill)),
            Ok(false) => None,
            Err(error) => Some(Err(error)),
        });
    for _ in 0..index {
        if matches.next().transpose()?.is_none() {
            return Ok(None);
        }
    }
    matches.next().transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_requiring_another_minion_do_not_target_the_commanded_minion() {
        let commander = 0x10000;
        assert!(has_command_target(None, commander));
        assert!(!has_command_target(Some(&[]), commander));
        assert!(!has_command_target(Some(&[commander]), commander));
        assert!(has_command_target(Some(&[commander, 0x20000]), commander));
        assert!(has_command_target(Some(&[commander, 0x20000]), 0x20000));
    }

    #[test]
    fn command_uses_the_deployment_source_group_and_deduplicates_entities() {
        let entries = [(1u32, 0x8080_0040u32), (2, 0x8006_0040), (1, 0x8080_0041)];
        let rows = entries
            .into_iter()
            .flat_map(|(id, source)| {
                let mut row = [0; DEPLOYMENT_STRIDE];
                row[..4].copy_from_slice(&id.to_le_bytes());
                row[4..8].copy_from_slice(&source.to_le_bytes());
                row
            })
            .collect::<Vec<_>>();
        assert_eq!(
            source_entities(&rows, 0x8080_1041),
            Some(BTreeSet::from([1]))
        );
        assert_eq!(source_entities(&rows, 0x8006_0040), None);
    }

    #[test]
    fn command_prefers_exact_id_then_selects_by_command_index() {
        let skills = [(10, 1), (20, 2), (30, 3)];
        let commandable = |address| Ok(address != 1);
        assert_eq!(
            resolve_entity_skill(&skills, 10, 0, commandable).unwrap(),
            Some((10, 1))
        );
        assert_eq!(
            resolve_entity_skill(&skills, 40, 1, commandable).unwrap(),
            Some((30, 3))
        );
        assert_eq!(
            resolve_entity_skill(&skills, 40, 2, commandable).unwrap(),
            None
        );
    }
}
