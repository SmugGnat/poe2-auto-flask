//! Bounded PoE2 awake entity observations, used only by rule readers.
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io;

use crate::enemy_buffs::{EnemyBuffs, EnemyEffects};
use crate::process::Process;

use super::buffs;
use super::memory::{component, invalid, resolve_component, u32_at, u64_at, valid_ptr};
use super::offsets::{
    commands::DEPLOYMENT_SOURCE, entities::*, skills::DEPLOYMENT_STRIDE, LIFE_HEALTH, VITAL_CURRENT,
};
use super::reader::{entity_id, read_metadata, with_player};
use super::{skills, Probe};

const MAX_AWAKE: usize = 4096;
const MAX_OWNED_EFFECTS: usize = 4096;
const WORLD_TO_GRID: f32 = 250.0 / 23.0;
const SCAN_RADIUS: f32 = 150.0;

#[derive(Default)]
pub(crate) struct Nearby {
    pub awake: usize,
    identified_monsters: usize,
    with_target_component: usize,
    hostile: usize,
    pub targetable: usize,
    pub enemies: Vec<(u8, f32)>,
    pub corpses: Vec<f32>,
    pub buffs: EnemyBuffs,
}

impl Nearby {
    pub(crate) fn report(&self) -> String {
        let ranks = std::array::from_fn::<_, 4, _>(|rank| {
            self.enemies
                .iter()
                .filter(|&&(rarity, _)| rarity as usize == rank)
                .count()
        });
        format!(
            "Nearby · {} awake entities · {} identified monsters · {} with Targetable · {} hostile candidates within 150 · {} targetable · {} enemies (N/M/R/U: {}/{}/{}/{}) · {} corpse candidates",
            self.awake, self.identified_monsters, self.with_target_component, self.hostile, self.targetable, self.enemies.len(),
            ranks[0], ranks[1], ranks[2], ranks[3], self.corpses.len()
        )
    }

    pub(crate) fn enemies_at(&self, radius: f32, rarity: u8) -> usize {
        self.enemies
            .iter()
            .filter(|&&(rank, distance)| rank >= rarity && distance <= radius * radius)
            .count()
    }

    pub(crate) fn corpses_at(&self, radius: f32) -> usize {
        self.corpses
            .iter()
            .filter(|&&distance| distance <= radius * radius)
            .count()
    }
}

#[derive(Default)]
pub(crate) struct Owned {
    pub count: usize,
    pub buff_counts: BTreeMap<String, usize>,
}

pub(crate) fn nearby(process: &Process, probe: &Probe) -> io::Result<Nearby> {
    with_player(process, probe, || {
        let center = position(process, probe.local_player)?;
        let entities = awake(process, probe)?;
        let mut result = Nearby {
            awake: entities.len(),
            ..Nearby::default()
        };
        for (id, entity) in entities {
            if entity == probe.local_player || !valid_entity(process, id, entity)? {
                continue;
            }
            let is_monster = read_metadata(process, entity).is_some_and(|name| {
                name.get(.."Metadata/Monsters/".len())
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("Metadata/Monsters/"))
            });
            if !is_monster {
                continue;
            }
            result.identified_monsters += 1;
            let Some(target) = resolve_component(process, entity, "Targetable") else {
                continue;
            };
            if process.read_u64(target + 8)? as usize != entity {
                continue;
            }
            result.with_target_component += 1;
            let [x, y] = position(process, entity)?;
            let distance = (x - center[0]).powi(2) + (y - center[1]).powi(2);
            if distance > SCAN_RADIUS.powi(2) {
                continue;
            }
            let reaction = component(process, entity, "Positioned")?;
            if process.read_exact::<1>(reaction + REACTION)?[0] & 0x7F == 1 {
                continue;
            }
            result.hostile += 1;
            let targetable = process.read_exact::<1>(target + TARGETABLE)?[0];
            if targetable > 1 {
                return Err(invalid("PoE2 targetability field failed validation"));
            }
            if targetable == 0 {
                continue;
            }
            result.targetable += 1;
            if !alive(process, entity)? {
                result.corpses.push(distance);
                continue;
            }
            let rarity = match resolve_component(process, entity, "ObjectMagicProperties") {
                Some(magic) => {
                    if process.read_u64(magic + 8)? as usize != entity {
                        return Err(invalid("PoE2 monster rarity owner changed"));
                    }
                    u8::try_from(process.read_i32(magic + RARITY)?)
                        .ok()
                        .filter(|&value| value <= 3)
                        .ok_or_else(|| invalid("PoE2 monster rarity unavailable"))?
                }
                None => 0,
            };
            let effects = buffs::entity_effects(process, entity)?;
            if effects
                .iter()
                .any(|effect| effect.definition_name.as_deref() == Some("hidden_monster"))
            {
                continue;
            }
            result.buffs.enemies.push(EnemyEffects {
                rarity,
                distance_squared: distance,
                names: effects
                    .into_iter()
                    .filter_map(|effect| effect.definition_name)
                    .collect(),
            });
            result.enemies.push((rarity, distance));
        }
        Ok(result)
    })
}

pub(crate) fn owned(process: &Process, probe: &Probe, read_buffs: bool) -> io::Result<Owned> {
    owned_from_sources(process, probe, read_buffs, None)
}

pub(crate) fn owned_for_skill(
    process: &Process,
    probe: &Probe,
    skills: &skills::Skills,
    skill: &str,
    read_buffs: bool,
) -> io::Result<Owned> {
    let sources = skills.deployment_sources(skill)?;
    owned_from_sources(process, probe, read_buffs, Some(&sources))
}

fn scoped_ids(deployments: &[u8], sources: Option<&BTreeSet<u32>>) -> BTreeSet<u32> {
    deployments
        .chunks_exact(DEPLOYMENT_STRIDE)
        .filter(|row| {
            sources.is_none_or(|sources| {
                sources.contains(&skills::deployment_source(u32_at(row, DEPLOYMENT_SOURCE)))
            })
        })
        .map(|row| u32_at(row, 0))
        .filter(|id| (1..0x4000_0000).contains(id))
        .collect()
}

fn owned_from_sources(
    process: &Process,
    probe: &Probe,
    read_buffs: bool,
    sources: Option<&BTreeSet<u32>>,
) -> io::Result<Owned> {
    with_player(process, probe, || {
        let deployments = skills::deployments(process, probe)?;
        let ids = scoped_ids(&deployments, sources);
        let mut result = Owned::default();
        let mut remaining = MAX_OWNED_EFFECTS;
        for entity in live_deployments(process, probe, &ids)? {
            result.count += 1;
            if !read_buffs {
                continue;
            }
            let effects = buffs::entity_effects(process, entity)?;
            remaining = remaining
                .checked_sub(effects.len())
                .ok_or_else(|| invalid("PoE2 owned buff scan exceeded its limit"))?;
            let names: BTreeSet<_> = effects
                .into_iter()
                .filter_map(|effect| effect.definition_name)
                .map(|name| name.to_ascii_lowercase())
                .collect();
            for name in names {
                *result.buff_counts.entry(name).or_default() += 1;
            }
        }
        if skills::deployments(process, probe)? != deployments {
            return Err(invalid("PoE2 deployed entities changed during read"));
        }
        Ok(result)
    })
}

pub(crate) fn owned_distances(
    process: &Process,
    probe: &Probe,
    sources: Option<&BTreeSet<u32>>,
) -> io::Result<Vec<f32>> {
    with_player(process, probe, || {
        let deployments = skills::deployments(process, probe)?;
        let ids = scoped_ids(&deployments, sources);
        let mut distances = Vec::new();
        let mut center = None;
        for entity in live_deployments(process, probe, &ids)? {
            let id = entity_id(process, entity)?;
            if !ids.contains(&id) {
                return Err(invalid("PoE2 owned entity changed before position read"));
            }
            if center.is_none() {
                center = Some(position(process, probe.local_player)?);
            }
            let [px, py] = center.expect("initialized player position");
            let [x, y] = position(process, entity)?;
            if !valid_entity(process, id, entity)? {
                return Err(invalid("PoE2 owned entity changed during position read"));
            }
            distances.push((x - px).powi(2) + (y - py).powi(2));
        }
        if skills::deployments(process, probe)? != deployments {
            return Err(invalid(
                "PoE2 deployed entities changed during distance read",
            ));
        }
        Ok(distances)
    })
}

fn awake_map(
    process: &Process,
    probe: &Probe,
) -> io::Result<(usize, [u8; 16], usize, usize, usize)> {
    let player_id = entity_id(process, probe.local_player)?;
    // The known area layouts place the map at a fixed distance from
    // LocalPlayer. Verify the player entry before choosing either layout.
    let (address, header, head, root, size) = AWAKE_FROM_LOCAL_PLAYER
        .into_iter()
        .find_map(|delta| {
            let address = probe.area_instance + probe.local_player_offset + delta;
            let header = process.read_exact::<16>(address).ok()?;
            let head = u64_at(&header, 0) as usize;
            let size = u32_at(&header, 8) as usize;
            if !valid_ptr(head) || size == 0 {
                return None;
            }
            let sentinel = process.read_exact::<0x20>(head).ok()?;
            let root = u64_at(&sentinel, 8) as usize;
            (sentinel[0x19] == 1
                && find_awake(process, head, root, player_id).ok().flatten()
                    == Some(probe.local_player))
            .then_some((address, header, head, root, size))
        })
        .ok_or_else(|| {
            invalid("PoE2 awake entity map could not be verified against the local player")
        })?;
    if size > MAX_AWAKE {
        return Err(invalid("PoE2 awake entity count exceeds the scan limit"));
    }
    Ok((address, header, head, root, size))
}

pub(super) fn live_deployments(
    process: &Process,
    probe: &Probe,
    ids: &BTreeSet<u32>,
) -> io::Result<Vec<usize>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let (address, header, head, root, _) = awake_map(process, probe)?;
    let mut result = Vec::new();
    for &id in ids {
        if let Some(entity) = find_awake(process, head, root, id)? {
            if valid_entity(process, id, entity)? && alive(process, entity)? {
                result.push(entity);
            }
        }
    }
    if process.read_exact::<16>(address)? != header {
        return Err(invalid("PoE2 awake entity map changed during read"));
    }
    Ok(result)
}

pub(super) fn awake(process: &Process, probe: &Probe) -> io::Result<Vec<(u32, usize)>> {
    let (address, header, head, root, size) = awake_map(process, probe)?;
    let mut seen = HashSet::with_capacity(size);
    let mut pending = vec![root];
    let mut result = Vec::with_capacity(size);
    while let Some(address) = pending.pop() {
        if address == head {
            continue;
        }
        if !valid_ptr(address) || seen.len() >= size || !seen.insert(address) {
            return Err(invalid("PoE2 awake entity tree changed during read"));
        }
        let node = process.read_exact::<0x30>(address)?;
        if node[0x19] != 0 {
            return Err(invalid("PoE2 awake entity tree node is invalid"));
        }
        pending.push(u64_at(&node, 0) as usize);
        pending.push(u64_at(&node, 0x10) as usize);
        let id = u32_at(&node, 0x20);
        if (1..0x4000_0000).contains(&id) {
            let entity = u64_at(&node, 0x28) as usize;
            if !valid_ptr(entity) {
                return Err(invalid("PoE2 awake entity pointer is invalid"));
            }
            result.push((id, entity));
        }
    }
    if seen.len() != size || process.read_exact::<16>(address)? != header {
        return Err(invalid("PoE2 awake entity tree changed during read"));
    }
    Ok(result)
}

fn find_awake(process: &Process, head: usize, root: usize, id: u32) -> io::Result<Option<usize>> {
    let mut next = root;
    for _ in 0..48 {
        if next == head {
            return Ok(None);
        }
        if !valid_ptr(next) {
            return Err(invalid("PoE2 awake entity link is invalid"));
        }
        let node = process.read_exact::<0x30>(next)?;
        if node[0x19] != 0 {
            return Err(invalid("PoE2 awake entity node changed during lookup"));
        }
        next = match id.cmp(&u32_at(&node, 0x20)) {
            std::cmp::Ordering::Less => u64_at(&node, 0) as usize,
            std::cmp::Ordering::Greater => u64_at(&node, 0x10) as usize,
            std::cmp::Ordering::Equal => {
                let address = u64_at(&node, 0x28) as usize;
                return if valid_ptr(address) {
                    Ok(Some(address))
                } else {
                    Err(invalid("PoE2 awake entity pointer is invalid"))
                };
            }
        };
    }
    Err(invalid("PoE2 awake entity map exceeded its lookup limit"))
}

pub(super) fn valid_entity(process: &Process, id: u32, address: usize) -> io::Result<bool> {
    Ok(process.read_exact::<1>(address + VALID)?[0] & 1 == 0 && entity_id(process, address)? == id)
}

pub(super) fn position(process: &Process, entity: usize) -> io::Result<[f32; 2]> {
    let render = component(process, entity, "Render")?;
    let values = process.read_exact::<8>(render + RENDER_XY)?;
    let coordinates = [0, 4].map(|offset| f32::from_bits(u32_at(&values, offset)) / WORLD_TO_GRID);
    if !coordinates
        .iter()
        .all(|coordinate| coordinate.is_finite() && coordinate.abs() < 1.0e6)
    {
        return Err(invalid("PoE2 entity position is invalid"));
    }
    Ok(coordinates)
}

pub(super) fn alive(process: &Process, entity: usize) -> io::Result<bool> {
    let life = component(process, entity, "Life")?;
    Ok(process.read_i32(life + LIFE_HEALTH + VITAL_CURRENT)? > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_scope_matches_both_sets_without_counting_other_summons_or_subskills() {
        let sources = BTreeSet::from([0x8506_0040]);
        let rows = [
            (1u32, 0x8506_0040u32),
            (2, 0x8506_0041),
            (3, 0x8080_0040),
            (4, 0x8506_1040),
            (1, 0x8506_0040),
        ]
        .into_iter()
        .flat_map(|(id, source)| {
            let mut row = [0; DEPLOYMENT_STRIDE];
            row[..4].copy_from_slice(&id.to_le_bytes());
            row[DEPLOYMENT_SOURCE..DEPLOYMENT_SOURCE + 4].copy_from_slice(&source.to_le_bytes());
            row
        })
        .collect::<Vec<_>>();
        assert_eq!(scoped_ids(&rows, Some(&sources)), BTreeSet::from([1, 2]));
        assert_eq!(scoped_ids(&rows, None), BTreeSet::from([1, 2, 3, 4]));
        assert!(scoped_ids(&[], Some(&sources)).is_empty());
    }

    #[test]
    fn nearby_counts_compare_poe2_rarity_and_squared_grid_distance() {
        let nearby = Nearby {
            enemies: vec![
                (0, 60.0_f32.powi(2)),
                (2, 75.0_f32.powi(2)),
                (3, 100.0_f32.powi(2)),
            ],
            corpses: vec![40.0_f32.powi(2), 80.0_f32.powi(2)],
            ..Nearby::default()
        };
        assert_eq!(nearby.enemies_at(60.0, 0), 1);
        assert_eq!(nearby.enemies_at(60.0, 1), 0);
        assert_eq!(nearby.enemies_at(100.0, 2), 2);
        assert_eq!(nearby.enemies_at(100.0, 3), 1);
        assert_eq!(nearby.corpses_at(60.0), 1);
        assert_eq!(nearby.corpses_at(100.0), 2);
    }
}
