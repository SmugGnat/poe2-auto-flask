//! PoE2 validated GameStateReader adapter, independent of the shared engine.
use std::io;

use crate::game_state::{GameStateReader, LiveVitals};
use crate::process::Process;

use super::Probe;

pub struct Adapter {
    probe: Probe,
    channeling: super::skills::channeling::Cache,
    hotbar_block_offset: crate::discovery_cache::DiscoveryCache<usize>,
}

impl Adapter {
    pub fn probe(process: &Process) -> io::Result<Self> {
        Ok(Self {
            probe: super::probe(process)?,
            channeling: Default::default(),
            hotbar_block_offset: Default::default(),
        })
    }

    pub(crate) fn channelled(
        &mut self,
        process: &Process,
        skill: &super::skills::Skill,
    ) -> io::Result<bool> {
        self.channeling.read(process, skill)
    }

    pub fn current_probe(&self) -> &Probe {
        &self.probe
    }

    pub fn into_probe(self) -> Probe {
        self.probe
    }

    pub(crate) fn hotbar_readiness(&mut self, process: &Process) -> io::Result<(&Probe, usize)> {
        let offset = *self
            .hotbar_block_offset
            .get_or_try_init(std::time::Instant::now(), || {
                super::hotbar::discover_block_offset(process, &self.probe)
            })?;
        Ok((&self.probe, offset))
    }

    pub fn character_name(&self, process: &Process) -> io::Result<String> {
        super::reader::with_player(process, &self.probe, || {
            super::player_name::read(
                process,
                self.probe.local_player,
                super::offsets::PLAYER_NAME,
            )
        })
    }
}

impl GameStateReader for Adapter {
    fn refresh(&mut self, process: &Process) -> io::Result<()> {
        self.probe = super::refresh(process, &self.probe)?;
        Ok(())
    }

    fn read_vitals(&self, process: &Process) -> io::Result<LiveVitals> {
        super::sample_vitals(process, &self.probe)
    }
}
