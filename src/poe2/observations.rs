//! Demand-driven PoE2 rule observations, independent of PoE1 readers.
use std::collections::BTreeMap;

use crate::poe2;
use crate::{
    game_state::VitalPool,
    process::Process,
    rule_runtime::{OwnedReading, SkillReadiness},
    session::GameSession,
};

/// None means not sampled; Some(None) means a read was unavailable this pass.
#[derive(Default)]
pub(crate) struct Observations {
    pub(crate) effects: Option<Option<poe2::buffs::EffectsSnapshot>>,
    pub(crate) ward: Option<Option<VitalPool>>,
    pub(crate) skills: Option<Option<poe2::skills::Skills>>,
    pub(crate) hotbar: Option<Option<poe2::hotbar::Hotbar>>,
    pub(crate) stats: Option<Option<poe2::stats::ResourceStats>>,
    darkness: Option<Result<poe2::stats::Darkness, String>>,
    hit_enemy_recently: Option<Option<bool>>,
    weapon_set: Option<Option<u32>>,
    pub(crate) requirements:
        BTreeMap<String, Result<poe2::requirements::SkillRequirements, String>>,
    pub(crate) ammo: Option<Option<poe2::ammo::Ammunition>>,
    pub(crate) glory: Option<Option<poe2::glory::Glory>>,
    pub(crate) power: BTreeMap<usize, Result<poe2::monster_power::Counter, String>>,
    pub(crate) commands: BTreeMap<usize, Result<Option<poe2::commands::CommandCooldown>, String>>,
    pub(crate) owned: BTreeMap<(String, bool), Option<OwnedReading>>,
}

impl Observations {
    /// Discard state that must be sampled again immediately before dispatch.
    /// Effects and resource stats retain the validated preflight snapshot.
    pub(crate) fn refresh_action(&mut self) {
        self.ward = None;
        self.hit_enemy_recently = None;
        self.weapon_set = None;
        self.hotbar = None;
        self.skills = None;
        self.requirements.clear();
        self.commands.clear();
        self.ammo = None;
        self.glory = None;
        self.power.clear();
        self.owned.clear();
    }

    pub(crate) fn effect_sample(
        &mut self,
        process: &Process,
        session: &mut GameSession,
    ) -> Option<&poe2::buffs::EffectsSnapshot> {
        self.effects
            .get_or_insert_with(|| {
                poe2::buffs::player_effects(process, session.poe2_probe().ok()?).ok()
            })
            .as_ref()
    }

    pub(crate) fn effects(
        &mut self,
        process: &Process,
        session: &mut GameSession,
    ) -> Option<&[poe2::buffs::StatusEffect]> {
        let sample = self.effect_sample(process, session)?;
        (sample.effects.len() == sample.status_effect_count).then_some(sample.effects.as_slice())
    }

    pub(crate) fn skills(
        &mut self,
        process: &Process,
        session: &mut GameSession,
    ) -> Option<&poe2::skills::Skills> {
        self.skills
            .get_or_insert_with(|| poe2::skills::skills(process, session.poe2_probe().ok()?).ok())
            .as_ref()
    }

    pub(crate) fn command_cooldown(
        &mut self,
        process: &Process,
        session: &mut GameSession,
        id: &str,
    ) -> Option<&Result<Option<poe2::commands::CommandCooldown>, String>> {
        self.skills(process, session)?;
        let skill = self.skills.as_ref()?.as_ref()?.find(id).ok()??;
        let probe = session.poe2_probe().ok()?;
        Some(self.commands.entry(skill.address).or_insert_with(|| {
            poe2::commands::read(process, probe, skill).map_err(|error| error.to_string())
        }))
    }

    pub(crate) fn uses_remaining(
        &mut self,
        process: &Process,
        session: &mut GameSession,
        id: &str,
    ) -> Option<u32> {
        self.skills(process, session)?;
        let skills = self.skills.as_ref()?.as_ref()?;
        let uses = skills.uses_remaining(id)?;
        let skill = skills.find(id).ok()??;
        let probe = session.poe2_probe().ok()?;
        (!poe2::commands::is_command(process, probe, skill).ok()?).then_some(uses)
    }

    pub(crate) fn stored_use_names(
        &mut self,
        process: &Process,
        session: &mut GameSession,
    ) -> Option<Vec<String>> {
        self.skills(process, session)?;
        let probe = session.poe2_probe().ok()?;
        self.skills.as_ref()?.as_ref()?.stored_use_names(|skill| {
            matches!(poe2::commands::is_command(process, probe, skill), Ok(false))
        })
    }

    pub(crate) fn ammo(
        &mut self,
        process: &Process,
        session: &mut GameSession,
    ) -> Option<&poe2::ammo::Ammunition> {
        self.skills(process, session)?;
        self.ammo
            .get_or_insert_with(|| {
                poe2::ammo::Ammunition::read(
                    process,
                    session.poe2_probe().ok()?,
                    self.skills.as_ref()?.as_ref()?,
                )
                .ok()
            })
            .as_ref()
    }

    pub(crate) fn ammo_remaining(
        &mut self,
        process: &Process,
        session: &mut GameSession,
        id: &str,
    ) -> Option<u32> {
        self.ammo(process, session)?;
        self.skills(process, session)?;
        self.ammo
            .as_ref()?
            .as_ref()?
            .remaining(
                process,
                session.poe2_probe().ok()?,
                self.skills.as_ref()?.as_ref()?,
                id,
            )
            .ok()
            .flatten()
    }

    pub(crate) fn ammo_names(
        &mut self,
        process: &Process,
        session: &mut GameSession,
    ) -> Option<Vec<String>> {
        self.ammo(process, session)?;
        self.skills(process, session)?;
        self.ammo
            .as_ref()?
            .as_ref()?
            .names(
                process,
                session.poe2_probe().ok()?,
                self.skills.as_ref()?.as_ref()?,
            )
            .ok()
    }

    pub(crate) fn glory(
        &mut self,
        process: &Process,
        session: &mut GameSession,
    ) -> Option<&poe2::glory::Glory> {
        self.skills(process, session)?;
        self.glory
            .get_or_insert_with(|| {
                poe2::glory::Glory::read(
                    process,
                    session.poe2_probe().ok()?,
                    self.skills.as_ref()?.as_ref()?,
                )
                .ok()
            })
            .as_ref()
    }

    pub(crate) fn glory_counter(
        &mut self,
        process: &Process,
        session: &mut GameSession,
        id: &str,
    ) -> Option<poe2::glory::Counter> {
        self.glory(process, session)?;
        self.skills(process, session)?;
        self.glory
            .as_ref()?
            .as_ref()?
            .counter(
                process,
                session.poe2_probe().ok()?,
                self.skills.as_ref()?.as_ref()?,
                id,
            )
            .ok()
            .flatten()
    }

    pub(crate) fn glory_names(
        &mut self,
        process: &Process,
        session: &mut GameSession,
    ) -> Option<Vec<String>> {
        self.glory(process, session)?;
        self.skills(process, session)?;
        self.glory
            .as_ref()?
            .as_ref()?
            .names(
                process,
                session.poe2_probe().ok()?,
                self.skills.as_ref()?.as_ref()?,
            )
            .ok()
    }

    pub(crate) fn power_counter(
        &mut self,
        process: &Process,
        session: &mut GameSession,
        id: &str,
    ) -> Option<&Result<poe2::monster_power::Counter, String>> {
        self.skills(process, session)?;
        let skill = self.skills.as_ref()?.as_ref()?.find(id).ok()??;
        let probe = session.poe2_probe().ok()?;
        Some(self.power.entry(skill.address).or_insert_with(|| {
            poe2::monster_power::read(process, probe, skill).map_err(|error| error.to_string())
        }))
    }

    pub(crate) fn power_names(
        &mut self,
        process: &Process,
        session: &mut GameSession,
    ) -> Option<Vec<String>> {
        self.skills(process, session)?;
        poe2::monster_power::names(
            process,
            session.poe2_probe().ok()?,
            self.skills.as_ref()?.as_ref()?,
        )
        .ok()
    }

    pub(crate) fn combo_names(
        &mut self,
        process: &Process,
        session: &mut GameSession,
    ) -> Option<Vec<String>> {
        let names = self.skills(process, session)?.names();
        Some(
            names
                .into_iter()
                .filter(|name| {
                    self.combo(process, session, name)
                        .is_some_and(|combo| combo.current.is_some())
                })
                .collect(),
        )
    }

    pub(crate) fn hotbar(
        &mut self,
        process: &Process,
        session: &mut GameSession,
    ) -> Option<&poe2::hotbar::Hotbar> {
        self.hotbar
            .get_or_insert_with(|| {
                poe2::hotbar::Hotbar::read(process, session.poe2_probe().ok()?).ok()
            })
            .as_ref()
    }

    pub(crate) fn requirements(
        &mut self,
        process: &Process,
        session: &mut GameSession,
        id: &str,
    ) -> Option<&Result<poe2::requirements::SkillRequirements, String>> {
        self.skills(process, session)?;
        let probe = session.poe2_probe().ok()?;
        let skills = self.skills.as_ref()?.as_ref()?;
        Some(
            self.requirements
                .entry(id.to_ascii_lowercase())
                .or_insert_with(|| {
                    poe2::requirements::read(process, probe, skills, id)
                        .map_err(|error| error.to_string())
                }),
        )
    }

    pub(crate) fn combo(
        &mut self,
        process: &Process,
        session: &mut GameSession,
        id: &str,
    ) -> Option<&poe2::combo::Combo> {
        self.requirements(process, session, id)?
            .as_ref()
            .ok()?
            .combo
            .as_ref()
            .ok()
    }

    pub(crate) fn ward(
        &mut self,
        process: &Process,
        session: &mut GameSession,
    ) -> Option<VitalPool> {
        *self
            .ward
            .get_or_insert_with(|| poe2::sample_ward(process, session.poe2_probe().ok()?).ok())
    }

    pub(crate) fn ward_cost(
        &mut self,
        process: &Process,
        session: &mut GameSession,
        id: &str,
    ) -> Option<u32> {
        self.requirements(process, session, id)?
            .as_ref()
            .ok()?
            .ward_cost
            .as_ref()
            .ok()
            .copied()
    }

    pub(crate) fn resource(
        &mut self,
        process: &Process,
        session: &mut GameSession,
        name: &str,
    ) -> Option<u16> {
        let stats = self
            .stats
            .get_or_insert_with(|| poe2::stats::read(process, session.poe2_probe().ok()?).ok())
            .as_ref()?;
        poe2::stats::resource_value(stats, name)
    }

    pub(crate) fn darkness(
        &mut self,
        process: &Process,
        session: &mut GameSession,
    ) -> &Result<poe2::stats::Darkness, String> {
        self.darkness.get_or_insert_with(|| {
            let probe = session.poe2_probe().map_err(|error| error.to_string())?;
            poe2::stats::darkness(process, probe).map_err(|error| error.to_string())
        })
    }

    pub(crate) fn hit_enemy_recently(
        &mut self,
        process: &Process,
        session: &mut GameSession,
    ) -> Option<bool> {
        *self.hit_enemy_recently.get_or_insert_with(|| {
            poe2::stats::hit_enemy_recently(process, session.poe2_probe().ok()?)
                .ok()
                .flatten()
        })
    }

    pub(crate) fn weapon_set(&mut self, process: &Process, probe: &poe2::Probe) -> Option<u32> {
        *self
            .weapon_set
            .get_or_insert_with(|| poe2::skills::current_weapon_set(process, probe))
    }

    pub(crate) fn stacks(
        &mut self,
        process: &Process,
        session: &mut GameSession,
        buff: &str,
        source: &str,
    ) -> Option<u16> {
        let name = buff.to_ascii_lowercase();
        if name == "rage" {
            return if source.is_empty() {
                self.resource(process, session, &name)
            } else {
                None
            };
        }
        if source.is_empty()
            && matches!(
                name.as_str(),
                "power_charge" | "frenzy_charge" | "endurance_charge"
            )
        {
            if let Some(stat) = self.resource(process, session, &name) {
                return Some(stat);
            }
        }
        let player_id = if source.is_empty() {
            None
        } else {
            self.skills(process, session)?;
            Some(poe2::entity_id(process, session.poe2_probe().ok()?.local_player).ok()?)
        };
        self.effects(process, session)?;
        let effects = &self.effects.as_ref()?.as_ref()?.effects;
        let matching = effects.iter().filter(|effect| {
            effect
                .definition_name
                .as_deref()
                .is_some_and(|id| id.eq_ignore_ascii_case(&name))
        });
        poe2::buffs::stack_count(process, matching, |effect| {
            let Some(player_id) = player_id else {
                return Some(true);
            };
            effect.matches_source(player_id, |id| {
                self.skills.as_ref()?.as_ref()?.source_matches(id, source)
            })
        })
    }

    pub(crate) fn owned_skill(
        &mut self,
        process: &Process,
        session: &mut GameSession,
        skill: &str,
        read_buffs: bool,
    ) -> Option<&OwnedReading> {
        self.skills(process, session)?;
        let probe = session.poe2_probe().ok()?;
        let skills = self.skills.as_ref()?.as_ref()?;
        self.owned
            .entry((skill.to_ascii_lowercase(), read_buffs))
            .or_insert_with(|| {
                poe2::entities::owned_for_skill(process, probe, skills, skill, read_buffs)
                    .ok()
                    .map(Into::into)
            })
            .as_ref()
    }

    pub(crate) fn skill_readiness(
        &mut self,
        process: &Process,
        session: &mut GameSession,
        id: &str,
        binding: Option<usize>,
    ) -> Option<SkillReadiness> {
        use poe2::skills::Readiness;
        let skills = self.skills(process, session)?;
        // Dispatch requires a verified active set. Dry Run must also retain
        // an unavailable result if that part of action validation cannot run.
        skills.weapon_set()?;
        let player_cooldown = skills.cooldown_readiness(id);
        match player_cooldown {
            Some(Readiness::NotFound) => return Some(SkillReadiness::NotFound),
            Some(Readiness::NotUsable) => return Some(SkillReadiness::NotUsable),
            Some(Readiness::Ambiguous) => return Some(SkillReadiness::Ambiguous),
            _ => {}
        }
        match self.command_cooldown(process, session, id)?.as_ref().ok()? {
            Some(cooldown) if !cooldown.ready => return Some(SkillReadiness::NotUsable),
            None if player_cooldown.is_none() => return None,
            _ => {}
        }
        self.hotbar(process, session)?;
        let bar = self.hotbar.as_ref()?.as_ref()?;
        let skills = self.skills.as_ref()?.as_ref()?;
        let (probe, block_offset) = session.poe2_hotbar_readiness(process).ok()?;
        Some(
            if bar.allows_skill(process, (probe, block_offset), skills, id, binding)? {
                SkillReadiness::Usable
            } else {
                SkillReadiness::NotUsable
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn final_dispatch_discards_both_cached_recent_hits_and_failed_reads() {
        for reading in [Some(true), Some(false), None] {
            let mut observations = Observations {
                hit_enemy_recently: Some(reading),
                ..Default::default()
            };
            observations.refresh_action();
            assert_eq!(observations.hit_enemy_recently, None);
        }
    }

    #[test]
    fn final_dispatch_discards_cached_weapon_set_observations() {
        for reading in [Some(0), Some(2), None] {
            let mut observations = Observations {
                weapon_set: Some(reading),
                ..Default::default()
            };
            observations.refresh_action();
            assert_eq!(observations.weapon_set, None);
        }
    }
}
