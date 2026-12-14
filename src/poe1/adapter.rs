//! PoE1-specific game-state adapter. Owns PoE1 pointers, specialized
//! snapshots and demand-driven reader caches, independently of PoE2.
use std::io;

use crate::area::AreaInfo;
use crate::game_state::{GameStateReader, LiveVitals};
use crate::process::Process;

use super::buffs::{BoneOfferingEffects, EffectCache, EffectsSnapshot};
use super::flasks::{FlaskCache, FlaskSnapshot};
use super::movement::MotionCache;
use super::nearby::{NearbyCache, NearbySnapshot};
use super::skills::{SkillCache, SkillId, SkillReadiness};
use super::Probe;

#[derive(Default)]
struct TickSnapshot {
    area: Option<AreaInfo>,
    flasks: Option<FlaskSnapshot>,
    effects: Option<EffectsSnapshot>,
    animation: Option<i32>,
}

pub struct Adapter {
    probe: Probe,
    tick: TickSnapshot,
    flask_cache: FlaskCache,
    effect_cache: EffectCache,
    offering_effects: BoneOfferingEffects,
    motion_cache: MotionCache,
    skill_cache: SkillCache,
    nearby_cache: NearbyCache,
}

impl Adapter {
    pub fn probe(process: &Process) -> io::Result<Self> {
        Ok(Self {
            probe: super::probe(process)?,
            tick: TickSnapshot::default(),
            flask_cache: FlaskCache::default(),
            effect_cache: EffectCache::default(),
            offering_effects: BoneOfferingEffects::default(),
            motion_cache: MotionCache::default(),
            skill_cache: SkillCache::default(),
            nearby_cache: NearbyCache::default(),
        })
    }

    pub fn begin_tick(&mut self) {
        self.tick = TickSnapshot::default();
    }

    pub fn player_metadata(&self) -> &str {
        &self.probe.metadata
    }

    pub fn character_name(&self, process: &Process) -> io::Result<String> {
        super::player_name::name(process, &self.probe)
    }

    pub fn verify_vitals(&self, process: &Process) -> io::Result<LiveVitals> {
        super::sample_vitals(process, &self.probe)
    }

    pub fn chat_active(&self, process: &Process) -> io::Result<bool> {
        super::chat::is_chat_active(process, &self.probe)
    }

    pub fn animation(&mut self, process: &Process) -> io::Result<i32> {
        if let Some(value) = self.tick.animation {
            return Ok(value);
        }
        let value = self.motion_cache.sample(process, &self.probe)?;
        self.tick.animation = Some(value);
        Ok(value)
    }

    pub fn verify_animation(&mut self, process: &Process) -> io::Result<i32> {
        self.motion_cache.sample(process, &self.probe)
    }

    /// All requested skills from one bounded Actor scan. Per-tick results
    /// are held by PoE1 TickState, not re-read by this adapter.
    pub fn skills(
        &mut self,
        process: &Process,
        requested: &[SkillId],
    ) -> io::Result<std::collections::BTreeMap<SkillId, SkillReadiness>> {
        self.skill_cache
            .sample_many(process, &self.probe, requested)
    }

    pub(crate) fn present_skills(
        &mut self,
        process: &Process,
    ) -> io::Result<std::collections::BTreeSet<SkillId>> {
        self.skill_cache.sample_present(process, &self.probe)
    }

    pub(crate) fn skill_ids(&mut self, process: &Process) -> io::Result<Vec<String>> {
        self.skill_cache.sample_ids(process, &self.probe)
    }

    pub(crate) fn named_skills(
        &mut self,
        process: &Process,
    ) -> io::Result<super::skills::NamedSkills> {
        self.skill_cache.sample_named(process, &self.probe)
    }

    /// Bypass the within-tick cache for a fresh pre-input buff check.
    pub fn verify_effects(&mut self, process: &Process) -> io::Result<EffectsSnapshot> {
        super::buffs::sample(process, &self.probe, &mut self.effect_cache)
    }

    pub(crate) fn stack_stats(
        &self,
        process: &Process,
    ) -> io::Result<std::collections::BTreeMap<u32, i32>> {
        super::buffs::read_stack_stats(process, &self.probe)
    }

    /// Bypass the within-tick cache before authorizing skill input.
    pub fn verify_skills(
        &mut self,
        process: &Process,
        requested: &[SkillId],
    ) -> io::Result<std::collections::BTreeMap<SkillId, SkillReadiness>> {
        self.skill_cache
            .sample_many(process, &self.probe, requested)
    }

    pub fn nearby(&mut self, process: &Process) -> io::Result<NearbySnapshot> {
        self.nearby_cache.sample(process, &self.probe)
    }

    pub(crate) fn enemy_buffs(
        &mut self,
        process: &Process,
        radius: u16,
        rarity: u8,
    ) -> io::Result<crate::enemy_buffs::EnemyBuffs> {
        self.nearby_cache
            .enemy_buffs(process, &self.probe, radius, rarity)
    }

    pub(crate) fn nearby_debug(
        &mut self,
        process: &Process,
    ) -> io::Result<super::nearby::NearbyDiagnostic> {
        self.nearby_cache.sample_debug(process, &self.probe)
    }

    pub(crate) fn owned_entities(
        &self,
        process: &Process,
        buffs: super::offering::OwnedBuffRead,
        sources: Option<&[u16]>,
    ) -> io::Result<super::offering::OwnedEntities> {
        super::offering::sample_owned(process, &self.probe, buffs, sources)
    }

    pub(crate) fn owned_distances(
        &self,
        process: &Process,
        sources: Option<&[u16]>,
    ) -> io::Result<Vec<f32>> {
        super::offering::owned_distances(process, &self.probe, sources)
    }

    pub(crate) fn deployment_counts(
        &self,
        process: &Process,
    ) -> io::Result<std::collections::BTreeMap<super::offering::Deployment, usize>> {
        super::offering::deployment_counts(process, &self.probe)
    }

    pub(crate) fn deployment_skills(
        &mut self,
        process: &Process,
        read_types: bool,
    ) -> io::Result<Vec<super::skills::DeploymentSkill>> {
        self.skill_cache
            .sample_deployment_skills(process, &self.probe, read_types)
    }

    pub(crate) fn minion_bone_offering(&mut self, process: &Process) -> io::Result<bool> {
        super::offering::bone_offering_active(process, &self.probe, &mut self.offering_effects)
    }

    pub fn area(&mut self, process: &Process) -> io::Result<&AreaInfo> {
        if self.tick.area.is_none() {
            self.tick.area = Some(super::area::read(process, &self.probe)?);
        }
        Ok(self.tick.area.as_ref().expect("PoE1 area just sampled"))
    }

    pub fn flasks(&mut self, process: &Process) -> io::Result<&FlaskSnapshot> {
        if self.tick.flasks.is_none() {
            self.tick.flasks = Some(super::flasks::sample(
                process,
                &self.probe,
                &mut self.flask_cache,
            )?);
        }
        Ok(self.tick.flasks.as_ref().expect("PoE1 flasks just sampled"))
    }

    pub(crate) fn verify_flasks(&mut self, process: &Process) -> io::Result<FlaskSnapshot> {
        super::flasks::sample(process, &self.probe, &mut self.flask_cache)
    }

    pub fn effects(&mut self, process: &Process) -> io::Result<&EffectsSnapshot> {
        if self.tick.effects.is_none() {
            self.tick.effects = Some(super::buffs::sample(
                process,
                &self.probe,
                &mut self.effect_cache,
            )?);
        }
        Ok(self
            .tick
            .effects
            .as_ref()
            .expect("PoE1 effects just sampled"))
    }

    pub(crate) fn sampled_effects(&self) -> Option<&EffectsSnapshot> {
        self.tick.effects.as_ref()
    }
}

impl GameStateReader for Adapter {
    fn refresh(&mut self, process: &Process) -> io::Result<()> {
        // Invalidate before attempting reconnection; never reuse stale samples
        // or cached component pointers if the area or player changed.
        self.begin_tick();
        self.flask_cache.clear();
        self.effect_cache.clear();
        self.offering_effects = BoneOfferingEffects::default();
        self.motion_cache.clear();
        self.skill_cache.clear();
        self.nearby_cache.clear();
        self.probe = super::refresh(process, &self.probe)?;
        Ok(())
    }

    fn read_vitals(&self, process: &Process) -> io::Result<LiveVitals> {
        super::sample_vitals(process, &self.probe)
    }
}
