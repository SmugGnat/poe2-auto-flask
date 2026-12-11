//! PoE2-specific modules. Game-specific readers and policies stay here.
pub mod adapter;
pub(crate) mod ammo;
pub mod area;
pub mod automation;
pub mod bindings;
pub mod buffs;
pub(crate) mod combo;
pub(crate) mod commands;
pub mod debug;
pub(crate) mod entities;
pub mod flasks;
pub(crate) mod glory;
pub(crate) mod hotbar;
mod memory;
mod metadata;
pub(crate) mod monster_power;
pub(crate) mod movement;
pub(crate) mod observations;
mod offsets;
mod player_name;
mod reader;
pub(crate) mod requirements;
pub(crate) mod skills;
pub(crate) mod stats;
mod trackers;
pub(crate) use reader::{entity_id, probe, refresh, sample_vitals, sample_ward, Probe};

const FLASK_SLOT_COUNT: usize = 2;

/// Executable names accepted by the PoE2 process discovery code.
pub(crate) const PROCESS_NAMES: &[&str] = &["PathOfExileSteam.exe", "PathOfExile.exe"];
