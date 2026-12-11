//! Interpret only PoE2 player animations into common movement states.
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
