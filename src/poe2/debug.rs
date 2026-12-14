use std::io;
use std::thread;
use std::time::{Duration, Instant};

use crate::area::AreaInfo;
use crate::config::Config;
use crate::game_state::{LiveVitals, VitalPool};
use crate::process::Process;

use super::area::resolve_area_info;
use super::buffs::{
    resolve_flask_lock_probe, resolve_flask_probe, sample_flask_effects, sample_flask_locks,
    EffectsSnapshot, FlaskLockProbe, FlaskLocks, FlaskProbe,
};
use super::flasks::{
    resolve_flask_inventory_probe, sample_flask_charges, FlaskChargeSnapshot, FlaskInventoryProbe,
};
use super::{refresh, sample_vitals, Probe};

const DEBUG_POLL_INTERVAL: Duration = Duration::from_millis(250);
const RULE_READ_INTERVAL: Duration = Duration::from_millis(750);

struct DebugRuntime {
    vitals: Probe,
    area: AreaInfo,
    raw_flasks: FlaskProbe,
    locks: FlaskLockProbe,
    charges: FlaskInventoryProbe,
}

impl DebugRuntime {
    fn resolve(process: &Process, vitals: Probe) -> io::Result<Self> {
        let area = resolve_area_info(process, &vitals)?;
        let raw_flasks = resolve_flask_probe(process, &vitals)?;
        let locks = resolve_flask_lock_probe(process, &vitals)?;
        let charges = resolve_flask_inventory_probe(process, &vitals)?;
        Ok(Self {
            vitals,
            area,
            raw_flasks,
            locks,
            charges,
        })
    }

    fn refresh(&mut self, process: &Process) -> io::Result<()> {
        let vitals = refresh(process, &self.vitals)?;
        *self = Self::resolve(process, vitals)?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
struct CandidateEffect {
    slot: Option<i16>,
    name: String,
    source_entity_id: Option<u32>,
    expected_player_id: u32,
    buff_type: Option<u8>,
    total_time: Option<f32>,
    time_left: Option<f32>,
    rejected: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq)]
struct DebugSnapshot {
    vitals: LiveVitals,
    locks: FlaskLocks,
    life_charges: Option<(i32, i32)>,
    mana_charges: Option<(i32, i32)>,
    status_effect_count: usize,
    candidates: Vec<CandidateEffect>,
}

pub fn run(
    process: &Process,
    vitals: Probe,
    config: &Config,
    config_loaded: bool,
) -> io::Result<()> {
    let mut runtime = DebugRuntime::resolve(process, vitals)?;
    print_debug_header(process, &runtime, config, config_loaded);

    let mut previous: Option<DebugSnapshot> = None;
    let mut refresh_notice_shown = false;
    let mut next_rule_read = Instant::now();
    let mut previous_rule_read = String::new();

    loop {
        let tick_started = Instant::now();
        if tick_started >= next_rule_read {
            next_rule_read = tick_started + RULE_READ_INTERVAL;
            let report = rule_reader_report(process, &runtime.vitals);
            if report != previous_rule_read {
                println!("{report}");
                previous_rule_read = report;
            }
        }

        let sample = sample_vitals(process, &runtime.vitals).and_then(|vitals| {
            let locks = sample_flask_locks(process, &mut runtime.locks)?;
            let charges = sample_flask_charges(process, &runtime.charges)?;
            let effects = sample_flask_effects(process, &runtime.raw_flasks)?;
            Ok((vitals, locks, charges, effects))
        });

        match sample {
            Ok((vitals, locks, charges, effects)) => {
                refresh_notice_shown = false;
                let snapshot = DebugSnapshot {
                    vitals,
                    locks,
                    life_charges: charge_pair(charges, 0),
                    mana_charges: charge_pair(charges, 1),
                    status_effect_count: effects.status_effect_count,
                    candidates: effects
                        .effects
                        .iter()
                        .filter_map(|effect| flask_candidate(effect, runtime.raw_flasks.player_id))
                        .collect(),
                };

                if previous.as_ref() != Some(&snapshot) {
                    print_debug_snapshot(&runtime.area, &snapshot);
                    previous = Some(snapshot);
                }
            }
            Err(error) => {
                if !process.is_alive().unwrap_or(false) {
                    return Ok(());
                }
                if !refresh_notice_shown {
                    println!("DEBUG: state changed/unavailable ({error}); re-resolving...");
                    refresh_notice_shown = true;
                }
                match runtime.refresh(process) {
                    Ok(()) => {
                        println!(
                            "DEBUG: area -> {} ({}, {})",
                            runtime.area.name,
                            runtime.area.id,
                            runtime.area.kind()
                        );
                        previous = None;
                        refresh_notice_shown = false;
                    }
                    Err(_) => thread::sleep(Duration::from_millis(250)),
                }
            }
        }

        let elapsed = tick_started.elapsed();
        if elapsed < DEBUG_POLL_INTERVAL {
            thread::sleep(DEBUG_POLL_INTERVAL - elapsed);
        }
    }
}

fn rule_reader_report(process: &Process, probe: &Probe) -> String {
    use super::{buffs, entities, skills, stats};

    let report = |reading: io::Result<String>| {
        reading.unwrap_or_else(|error| format!("Unavailable ({error})"))
    };
    let rage = report(stats::debug_rage(process, probe));
    let nearby = report(entities::nearby(process, probe).map(|sample| sample.report()));
    let effects = buffs::player_effects(process, probe);
    let effect_details = match &effects {
        Ok(EffectsSnapshot {
            status_effect_count,
            effects: raw,
        }) => {
            let names = raw
                .iter()
                .take(64)
                .filter_map(|effect| {
                    let name = effect.definition_name.as_deref()?;
                    Some(match effect.charges {
                        Some(count) if count > 0 => format!("{name} × {count}"),
                        _ => name.to_owned(),
                    })
                })
                .collect::<Vec<_>>();
            format!(
                "{} / {status_effect_count} named · {}",
                raw.len(),
                names.join(", ")
            )
        }
        Err(error) => format!("Unavailable ({error})"),
    };
    let skills = report(skills::skills(process, probe).map(|skills| {
        skills
            .names()
            .iter()
            .filter_map(|id| {
                let combo = super::requirements::read(process, probe, &skills, id)
                    .ok()?
                    .combo
                    .ok()?;
                let current = combo.current?;
                let required = match combo.required {
                    Ok(Some(points)) => format!("{points} required"),
                    Ok(None) => "requirement unavailable".into(),
                    Err(error) => format!("requirement unavailable ({error})"),
                };
                Some(format!(
                    "{}\n  {id} Combo · {current} current / {required}",
                    skills.reader_details(id)
                ))
            })
            .collect::<Vec<_>>()
            .join(
                "
  ",
            )
    }));
    format!(
        "PoE2 Rule Readers
  {rage}
  {nearby}
  Buffs · {effect_details}
  Combo · {}",
        if skills.is_empty() {
            "No Combo skills identified"
        } else {
            &skills
        }
    )
}

fn print_debug_header(
    process: &Process,
    runtime: &DebugRuntime,
    config: &Config,
    config_loaded: bool,
) {
    let module = process.main_module();
    println!("Mode: DEBUG (read-only)\n");
    println!("Process");
    println!("  PID       : {}", process.pid());
    println!("  Module    : {}", module.name);
    println!("  Base      : 0x{:016X}", module.base_address);
    println!("  Image size: {} bytes", module.size);
    println!(
        "  Section   : {} @ 0x{:016X} + 0x{:X}",
        runtime.vitals.text_section.name,
        runtime.vitals.text_section.address,
        runtime.vitals.text_section.size
    );

    println!("\nResolved state");
    println!("  GameState : 0x{:016X}", runtime.vitals.game_state);
    println!("  InGame    : 0x{:016X}", runtime.vitals.in_game_state);
    println!("  Area      : 0x{:016X}", runtime.vitals.area_instance);
    println!("  Player    : 0x{:016X}", runtime.vitals.local_player);
    println!("  Life comp : 0x{:016X}", runtime.vitals.life_component);
    println!("  Metadata  : {}", runtime.vitals.metadata);
    println!(
        "  Initial   : HP {} | Mana {} | ES {}",
        vital_text(runtime.vitals.health),
        runtime
            .vitals
            .mana
            .map(vital_text)
            .unwrap_or_else(|| "n/a".to_string()),
        runtime
            .vitals
            .energy_shield
            .map(vital_text)
            .unwrap_or_else(|| "n/a".to_string())
    );

    println!("\nArea metadata");
    println!("  Name      : {}", runtime.area.name);
    println!("  Id        : {}", runtime.area.id);
    println!("  Act       : {}", runtime.area.act);
    println!("  Type      : {}", runtime.area.kind());
    println!(
        "  WorldData : InGame+0x{:X} -> 0x{:016X}",
        runtime.area.world_data_offset, runtime.area.world_data
    );
    println!("  Area row  : 0x{:016X}", runtime.area.area_row);

    println!("\nFlask inventory");
    println!("  PlayerData: 0x{:016X}", runtime.charges.player_data);
    println!("  Inventory : 0x{:016X}", runtime.charges.flask_inventory);
    println!(
        "  Grid      : {}x{} ({} cells)",
        runtime.charges.width, runtime.charges.height, runtime.charges.item_cells
    );

    println!("\nConfig");
    println!(
        "  Source    : {}",
        if config_loaded {
            "loaded configuration"
        } else {
            "built-in defaults"
        }
    );
    println!(
        "  Life      : {} <= {:.1}%",
        if config.health.enabled { "ON" } else { "OFF" },
        config.health.threshold_percent
    );
    println!(
        "  Mana      : {} <= {:.1}%",
        if config.mana.enabled { "ON" } else { "OFF" },
        config.mana.threshold_percent
    );
    println!(
        "  Hideout   : {}",
        if config.general.enable_in_hideout {
            "enabled"
        } else {
            "disabled"
        }
    );
    println!("\nLive read-only state follows. Ctrl+C exits.\n");
}

fn print_debug_snapshot(area: &AreaInfo, snapshot: &DebugSnapshot) {
    println!(
        "HP {} | Mana {} | ES {} | Area: {} ({})",
        vital_text(snapshot.vitals.health),
        snapshot
            .vitals
            .mana
            .map(vital_text)
            .unwrap_or_else(|| "n/a".to_string()),
        snapshot
            .vitals
            .energy_shield
            .map(vital_text)
            .unwrap_or_else(|| "n/a".to_string()),
        area.name,
        area.kind()
    );
    println!(
        "  Life flask: lock={} charges={} | Mana flask: lock={} charges={} | status effects={}",
        yes_no(snapshot.locks.slots[0]),
        charge_text(snapshot.life_charges),
        yes_no(snapshot.locks.slots[1]),
        charge_text(snapshot.mana_charges),
        snapshot.status_effect_count
    );

    for effect in &snapshot.candidates {
        println!("  Flask effect: {} | raw slot={} | source={} expected={} | type={} | time left={} total={} | {}",
            effect.name, optional(effect.slot), optional(effect.source_entity_id), effect.expected_player_id,
            optional(effect.buff_type), optional(effect.time_left), optional(effect.total_time),
            effect.rejected.map_or_else(|| "eligible for active-effect lock".to_owned(), |reason| format!("REJECTED: {reason}")));
    }
}

fn optional(value: Option<impl std::fmt::Display>) -> String {
    value.map_or_else(
        || "unavailable/non-finite".into(),
        |value| value.to_string(),
    )
}

fn is_flask_candidate(name: &str, buff_type: Option<u8>) -> bool {
    buff_type == Some(4) || name.contains("flask") || name == "visual_display_buff"
}

fn flask_candidate(effect: &super::buffs::StatusEffect, player: u32) -> Option<CandidateEffect> {
    let name = effect.definition_name.as_deref().unwrap_or("unreadable");
    if !is_flask_candidate(name, effect.buff_type) {
        return None;
    }
    Some(CandidateEffect {
        slot: effect.flask_slot,
        name: name.to_owned(),
        source_entity_id: effect.source_entity_id,
        expected_player_id: player,
        buff_type: effect.buff_type,
        total_time: effect.total_time,
        time_left: effect.time_left,
        rejected: effect.flask_lock_rejection(player),
    })
}

fn charge_pair(snapshot: FlaskChargeSnapshot, slot: usize) -> Option<(i32, i32)> {
    snapshot.slots[slot].map(|state| (state.current, state.per_use))
}

fn vital_text(pool: VitalPool) -> String {
    let percent = pool
        .percentage()
        .map(|value| format!("{value:.1}%"))
        .unwrap_or_else(|| "?".to_string());
    format!("{}/{} ({percent})", pool.current, pool.usable_max())
}

fn charge_text(charges: Option<(i32, i32)>) -> String {
    charges
        .map(|(current, per_use)| format!("{current}/{per_use}"))
        .unwrap_or_else(|| "empty/unreadable".to_string())
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "YES"
    } else {
        "NO"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flask_diagnostics_keep_named_or_typed_effects_even_when_the_gate_rejects_them() {
        assert!(is_flask_candidate("flask_effect_mana", Some(1)));
        assert!(is_flask_candidate("flask_effect_mana", None));
        assert!(is_flask_candidate("unreadable", Some(4)));
        assert!(is_flask_candidate("visual_display_buff", Some(1)));
        assert!(!is_flask_candidate(
            "mantra_of_destruction_tracker",
            Some(1)
        ));
        assert_eq!(optional(Some(3.5f32)), "3.5");
        assert_eq!(optional(None::<u32>), "unavailable/non-finite");
    }
}
