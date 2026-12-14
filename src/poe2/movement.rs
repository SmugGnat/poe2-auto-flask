//! PoE2 animation states and demand-driven position reads for held casts.
use std::io;

use crate::{game_state::MovementState, process::Process};

use super::{memory::component, offsets::skills::ANIMATION, reader::with_player, Probe};

pub(crate) fn read(process: &Process, probe: &Probe) -> io::Result<MovementState> {
    with_player(process, probe, || {
        let actor = component(process, probe.local_player, "Actor")?;
        let animation = process.read_i32(actor + ANIMATION)? as u32;
        probe.data.movement(process, probe.local_player, animation)
    })
}

/// Only requested for movement-gated holds; reads the player's existing Render
/// coordinates without starting a nearby/entity scan.
pub(crate) fn position(process: &Process, probe: &Probe) -> io::Result<[f32; 2]> {
    with_player(process, probe, || {
        super::entities::position(process, probe.local_player)
    })
}
