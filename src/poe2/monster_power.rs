//! On-demand prediction of a PoE2 warcry's nearby Monster Power.
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

use crate::process::Process;

use super::{
    entities,
    memory::{component, invalid, resolve_component, u32_at, valid_ptr},
    offsets::{
        entities::{RARITY, REACTION},
        monster_power::*,
    },
    reader::{read_metadata, with_player},
    skills::{Skill, Skills},
    stats, Probe,
};

pub(in crate::poe2) mod discovery;

const POWER_SCALE: f32 = 100.0;

pub(crate) struct Counter {
    pub current: f64,
    pub radius: u32,
    pub enemies: usize,
}

struct Settings {
    radius: u32,
    increased: i32,
    more: i32,
    minimum: i32,
    minimum_ten: bool,
    infinite: bool,
}

impl Settings {
    fn from_values(values: [i32; 12]) -> io::Result<Self> {
        let [warcry, counts, radius, increased, more, minimum, quality, minimum_ten, infinite, allies, corpses, stunned] =
            values;
        if warcry == 0 || counts == 0 {
            return Err(invalid("Selected skill does not use nearby Monster Power"));
        }
        if allies != 0 || corpses != 0 || stunned != 0 {
            return Err(invalid(
                "Monster Power from allies, corpses or heavy-stun-only skills is not yet supported",
            ));
        }
        let radius = u32::try_from(radius)
            .ok()
            .filter(|&r| r > 0 && r <= 10_000)
            .ok_or_else(|| invalid("PoE2 Monster Power skill radius is unavailable"))?;
        if increased < -100
            || more < -100
            || increased > 100_000
            || more > 100_000
            || minimum < 0
            || quality < 0
        {
            return Err(invalid("PoE2 Monster Power modifiers failed validation"));
        }
        Ok(Self {
            radius,
            increased,
            more,
            minimum: minimum.max(quality),
            minimum_ten: minimum_ten != 0,
            infinite: infinite != 0,
        })
    }
}

pub(crate) fn names(process: &Process, probe: &Probe, skills: &Skills) -> io::Result<Vec<String>> {
    let all = probe.data.power(process, probe.local_player)?;
    let keys = [all[0], all[1]];
    let mut names = BTreeSet::new();
    for skill in &skills.entries {
        let [warcry, counts] = stats::skill_values(process, skill.address, keys)?;
        if warcry != 0 && counts != 0 {
            names.insert(skill.preferred_id().to_owned());
        }
    }
    Ok(names.into_iter().collect())
}

pub(crate) fn read(process: &Process, probe: &Probe, skill: &Skill) -> io::Result<Counter> {
    with_player(process, probe, || {
        let keys = probe.data.power(process, probe.local_player)?;
        let values = stats::skill_values(process, skill.address, keys)?;
        let settings = Settings::from_values(values)?;
        let entity_keys = probe.data.entity_power(process, probe.local_player)?;
        let rules = probe.data.power_rules(process, probe.local_player, skill)?;
        let weights = rules.weights;
        let relations = &rules.relations;
        let player = component(process, probe.local_player, "Positioned")?;
        let center = grid_position(process, player)?;
        let reaction = process.read_exact::<1>(player + REACTION)?[0];
        let mut base_values = BTreeMap::new();
        let mut total = 0i64;
        let mut enemies = 0;
        for (id, entity) in entities::awake(process, probe)? {
            if entity == probe.local_player || !entities::valid_entity(process, id, entity)? {
                continue;
            }
            if !read_metadata(process, entity)
                .is_some_and(|name| name.starts_with("Metadata/Monsters/"))
            {
                continue;
            }
            let positioned = component(process, entity, "Positioned")?;
            let position = grid_position(process, positioned)?;
            let size = process.read_exact::<1>(positioned + COLLISION_RADIUS)?[0] as i8;
            if size < 0 {
                return Err(invalid("PoE2 monster collision radius is invalid"));
            }
            if !in_range(center, position, settings.radius, size as u32) {
                continue;
            }
            let target_reaction = process.read_exact::<1>(positioned + REACTION)?[0];
            // The game's relation bit means allied, so exclude set bits.
            let relation = (usize::from(reaction) << 8) | usize::from(target_reaction);
            if relations[relation >> 3] & (1 << (relation & 7)) != 0
                || !entities::alive(process, entity)?
            {
                continue;
            }
            let modifiers = stats::entity_values(process, entity, entity_keys)?;
            if modifiers[0] != 0 || modifiers[7] != 0 {
                continue;
            }
            let rarity = resolve_component(process, entity, "ObjectMagicProperties")
                .map(|_| {
                    component(process, entity, "ObjectMagicProperties")
                        .and_then(|address| process.read_i32(address + RARITY))
                })
                .transpose()?
                .unwrap_or(0);
            let rank = usize::try_from(rarity)
                .ok()
                .filter(|&rank| rank < weights.len())
                .ok_or_else(|| invalid("PoE2 Monster Power rarity is invalid"))?;
            let monster = component(process, entity, "Monster")?;
            let definition = process.read_u64(monster + MONSTER_DEFINITION)? as usize;
            if !valid_ptr(definition) {
                return Err(invalid("PoE2 monster definition is unavailable"));
            }
            let row = process.read_u64(definition + DEFINITION_ROW)? as usize;
            if !valid_ptr(row) {
                return Err(invalid("PoE2 monster Power metadata is unavailable"));
            }
            let base = match base_values.get(&row) {
                Some(&value) => value,
                None => {
                    let value = process.read_i32(row + BASE_POWER)?;
                    if !(0..=100_000).contains(&value) {
                        return Err(invalid("PoE2 base Monster Power is invalid"));
                    }
                    base_values.insert(row, value);
                    value
                }
            };
            let power = entity_power(base, rank, weights, modifiers)?;
            if !entities::valid_entity(process, id, entity)? {
                return Err(invalid("PoE2 Monster Power entity changed during read"));
            }
            total += i64::from(power);
            enemies += usize::from(power > 0);
        }
        if stats::skill_values(process, skill.address, keys)? != values {
            return Err(invalid("PoE2 Monster Power skill changed during read"));
        }
        let minimum = if settings.minimum_ten {
            settings.minimum.max(rules.minimum)
        } else {
            settings.minimum
        };
        let infinite = if settings.infinite {
            Some(rules.infinite)
        } else {
            None
        };
        Ok(Counter {
            current: adjusted_power(total, settings.increased, settings.more, minimum, infinite)?,
            radius: settings.radius,
            enemies,
        })
    })
}

fn grid_position(process: &Process, positioned: usize) -> io::Result<[i32; 2]> {
    let bytes = process.read_exact::<8>(positioned + GRID_XY)?;
    let xy = [u32_at(&bytes, 0) as i32, u32_at(&bytes, 4) as i32];
    if xy.iter().any(|&v| v.unsigned_abs() > 1_000_000) {
        return Err(invalid("PoE2 Monster Power position is invalid"));
    }
    Ok(xy)
}

fn in_range(center: [i32; 2], target: [i32; 2], radius: u32, collision: u32) -> bool {
    let dx = i64::from(target[0]) - i64::from(center[0]);
    let dy = i64::from(target[1]) - i64::from(center[1]);
    dx * dx + dy * dy <= (i64::from(radius) + i64::from(collision)).pow(2)
}

fn entity_power(base: i32, rank: usize, weights: [u32; 4], modifiers: [i32; 9]) -> io::Result<i32> {
    let [ignore, player, extra, challenge, double, afflicted, more, hidden, always_double] =
        modifiers;
    if ignore != 0 || hidden != 0 {
        return Ok(0);
    }
    if player != 0 {
        return Err(invalid(
            "Player-like Monster Power contribution is not yet supported",
        ));
    }
    let mut power = if rank == 3 { POWER_SCALE } else { base as f32 } * weights[rank] as f32;
    power += (i64::from(extra) + i64::from(challenge)) as f32 * POWER_SCALE;
    if always_double != 0 || (double != 0 && afflicted != 0) {
        power *= 2.0;
    }
    power *= (100i64 + i64::from(more)) as f32 / POWER_SCALE;
    if !power.is_finite() || power < 0.0 || power >= i32::MAX as f32 {
        return Err(invalid("PoE2 Monster Power contribution is invalid"));
    }
    Ok(power as i32)
}

fn adjusted_power(
    total: i64,
    increased: i32,
    more: i32,
    minimum: i32,
    infinite: Option<u32>,
) -> io::Result<f64> {
    let value = total as f32
        * ((100i64 + i64::from(increased)) as f32 / POWER_SCALE)
        * ((100i64 + i64::from(more)) as f32 / POWER_SCALE);
    if !value.is_finite() || value < 0.0 || value >= i32::MAX as f32 {
        return Err(invalid("PoE2 total Monster Power is invalid"));
    }
    let value = i64::from(value as i32).max(i64::from(minimum) * 100);
    Ok(infinite.map_or(value as f64, f64::from) / f64::from(POWER_SCALE))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn power_matches_fractional_monsters_rarity_and_client_rounding() {
        let weights = [1, 2, 5, 20];
        assert_eq!(entity_power(150, 0, weights, [0; 9]).unwrap(), 150);
        assert_eq!(entity_power(110, 1, weights, [0; 9]).unwrap(), 220);
        assert_eq!(entity_power(150, 2, weights, [0; 9]).unwrap(), 750);
        assert_eq!(entity_power(150, 3, weights, [0; 9]).unwrap(), 2000);
        assert_eq!(adjusted_power(750, 0, 0, 0, None).unwrap(), 7.5);
        assert_eq!(adjusted_power(750, 50, -50, 0, None).unwrap(), 5.62);
        assert_eq!(adjusted_power(0, 0, 0, 10, None).unwrap(), 10.0);
        assert_eq!(adjusted_power(0, 0, 0, 0, Some(999999)).unwrap(), 9999.99);
    }
    #[test]
    fn excludes_hidden_ignored_and_out_of_range_contributions() {
        assert_eq!(
            entity_power(100, 0, [1, 2, 5, 20], [1, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap(),
            0
        );
        assert_eq!(
            entity_power(100, 0, [1, 2, 5, 20], [0, 0, 0, 0, 0, 0, 0, 1, 0]).unwrap(),
            0
        );
        assert!(in_range([0, 0], [54, 0], 50, 4));
        assert!(!in_range([0, 0], [55, 0], 50, 4));
        let mut values = [1, 1, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        assert!(Settings::from_values(values).is_ok());
        values[9] = 1;
        assert!(Settings::from_values(values).is_err());
        values[9] = 0;
        values[1] = 0;
        assert!(Settings::from_values(values).is_err());
    }

    #[test]
    fn conditional_and_unconditional_doubling_do_not_compound() {
        let weights = [1, 2, 5, 20];
        for (conditional, afflicted, unconditional, expected) in [
            (1, 0, 0, 100),
            (1, 1, 0, 200),
            (0, 0, 1, 200),
            (1, 1, 1, 200),
        ] {
            let modifiers = [0, 0, 0, 0, conditional, afflicted, 0, 0, unconditional];
            assert_eq!(entity_power(100, 0, weights, modifiers).unwrap(), expected);
        }
    }
}
