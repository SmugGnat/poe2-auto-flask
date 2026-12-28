//! PoE2 equipped skills, cooldown counts and deployed entity identifiers.
use std::collections::{BTreeMap, BTreeSet};
use std::io;

use crate::process::Process;
use crate::rules::WEAPON_SET_COUNT;

use super::memory::{component, invalid, u32_at, u64_at, valid_ptr, vector, vector_range};
use super::offsets::skills::*;
use super::reader::with_player;
use super::Probe;

pub(crate) mod channeling;

// Equipment skill IDs use 40/41/42 for the three supported weapon sets.
// Keep unsupported selector/source encodings unavailable.
const WEAPON_SET_SOURCE: u32 = 0x40;

pub(crate) struct Skill {
    pub name: String,
    granted_id: Option<String>,
    pub address: usize,
    pub runtime_id: u32,
    has_cooldown: bool,
}

impl Skill {
    pub(crate) fn preferred_id(&self) -> &str {
        self.granted_id.as_deref().unwrap_or(&self.name)
    }

    fn matches(&self, id: &str) -> bool {
        matching_id(self.preferred_id(), id) || matching_id(&self.name, id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Uses {
    maximum: u32,
    pub(super) remaining: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Readiness {
    NotFound,
    NotUsable,
    Ambiguous,
    Usable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LookupError {
    Ambiguous,
}

pub(crate) struct Skills {
    pub entries: Vec<Skill>,
    cooldowns: Option<BTreeMap<u32, Option<Uses>>>,
    weapon_set: Option<u32>,
    visible_slots: BTreeSet<usize>,
}

impl Skills {
    pub(crate) fn weapon_set(&self) -> Option<u32> {
        self.weapon_set
    }

    /// The active selector alone cannot reveal an inactive third set.
    pub(crate) fn third_weapon_set_confirmed(&self) -> bool {
        match self.weapon_set {
            Some(2) => true,
            Some(0 | 1) => self
                .entries
                .iter()
                .any(|skill| runtime_weapon_set(skill.runtime_id) == Some(2)),
            _ => false,
        }
    }

    pub(crate) fn find(&self, name: &str) -> Result<Option<&Skill>, LookupError> {
        let matching = || self.entries.iter().filter(|skill| skill.matches(name));
        let mut all = matching();
        let Some(first) = all.next() else {
            return Ok(None);
        };
        let Some(second) = all.next() else {
            return Ok(Some(first));
        };
        // Variants of one grant share their source except for its set index.
        // The slot can keep pointing at the other set after a weapon swap.
        if same_weapon_set_variant(first, second)
            && all.all(|skill| same_weapon_set_variant(first, skill))
        {
            if let Some(weapon_set) = self.weapon_set {
                let mut current = matching()
                    .filter(|skill| runtime_weapon_set(skill.runtime_id) == Some(weapon_set));
                if let (Some(skill), None) = (current.next(), current.next()) {
                    return Ok(Some(skill));
                }
            }
        }
        let mut slotted = matching().filter(|skill| self.visible_slots.contains(&skill.address));
        if let Some(selected) = slotted.next() {
            if slotted.next().is_none() {
                return Ok(Some(selected));
            }
        }
        let mut exact = matching().filter(|skill| skill.preferred_id().eq_ignore_ascii_case(name));
        match (exact.next(), exact.next()) {
            (Some(skill), None) => Ok(Some(skill)),
            _ => Err(LookupError::Ambiguous),
        }
    }

    pub(crate) fn matches_slot(&self, name: &str, address: usize) -> bool {
        let Some(selected) = self.find(name).ok().flatten() else {
            return false;
        };
        selected.address == address
            || self
                .entries
                .iter()
                .any(|entry| entry.address == address && same_weapon_set_variant(selected, entry))
    }

    pub(crate) fn cooldown_readiness(&self, name: &str) -> Option<Readiness> {
        let skill = match self.find(name) {
            Ok(Some(skill)) => skill,
            Ok(None) => return Some(Readiness::NotFound),
            Err(LookupError::Ambiguous) => return Some(Readiness::Ambiguous),
        };
        match self.cooldowns.as_ref()?.get(&skill.runtime_id) {
            Some(Some(uses)) if uses.remaining == 0 => Some(Readiness::NotUsable),
            Some(Some(_)) => Some(Readiness::Usable),
            None if !skill.has_cooldown => Some(Readiness::Usable),
            _ => None,
        }
    }

    pub(crate) fn reader_details(&self, name: &str) -> String {
        let candidates = self
            .entries
            .iter()
            .filter(|skill| skill.matches(name))
            .take(8)
            .map(|skill| format!("{:08X}", skill.runtime_id))
            .collect::<Vec<_>>();
        let selected = self
            .find(name)
            .ok()
            .flatten()
            .map(|skill| format!("{:08X}", skill.runtime_id));
        let weapon_set = self
            .weapon_set
            .map(|index| (index + 1).to_string())
            .unwrap_or_else(|| "?".into());
        let cooldown = match self.cooldown_readiness(name) {
            Some(Readiness::Usable) => "Available",
            Some(Readiness::NotUsable) => "Recharging",
            _ => "Unavailable",
        };
        format!(
            "{name} · weapon set {weapon_set} · records [{}] · selected {} · cooldown {cooldown}",
            candidates.join(", "),
            selected.as_deref().unwrap_or("unavailable")
        )
    }

    pub(crate) fn present(&self, name: &str) -> bool {
        self.entries.iter().any(|skill| skill.matches(name))
    }

    pub(crate) fn names(&self) -> Vec<String> {
        self.entries
            .iter()
            .map(|skill| skill.preferred_id().to_owned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub(crate) fn deployment_sources(&self, name: &str) -> io::Result<BTreeSet<u32>> {
        let matching: Vec<_> = self
            .entries
            .iter()
            .filter(|skill| skill.matches(name))
            .collect();
        if matching.is_empty() {
            return Err(invalid("PoE2 deployment source skill is unavailable"));
        }
        let mut sources = BTreeSet::new();
        for skill in &matching {
            let source = deployment_source(skill.runtime_id);
            if self
                .entries
                .iter()
                .any(|other| deployment_source(other.runtime_id) == source && !other.matches(name))
            {
                return Err(invalid("PoE2 deployment source skill is ambiguous"));
            }
            sources.insert(source);
        }
        Ok(sources)
    }

    pub(crate) fn source_matches(&self, runtime_id: u32, name: &str) -> Option<bool> {
        self.entries
            .iter()
            .find(|skill| skill.runtime_id == runtime_id)
            .map(|skill| skill.matches(name))
    }

    pub(crate) fn uses_remaining(&self, name: &str) -> Option<u32> {
        let skill = self.find(name).ok()??;
        Some(
            self.cooldowns
                .as_ref()?
                .get(&skill.runtime_id)?
                .as_ref()?
                .remaining,
        )
    }

    pub(crate) fn stored_use_names(
        &self,
        is_player_skill: impl Fn(&Skill) -> bool,
    ) -> Option<Vec<String>> {
        let cooldowns = self.cooldowns.as_ref()?;
        Some(
            self.entries
                .iter()
                .filter(|skill| {
                    cooldowns
                        .get(&skill.runtime_id)
                        .and_then(Option::as_ref)
                        .is_some_and(|uses| uses.maximum > 1)
                        && is_player_skill(skill)
                })
                .map(Skill::preferred_id)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(str::to_owned)
                .collect(),
        )
    }
}

fn same_weapon_set_variant(left: &Skill, right: &Skill) -> bool {
    left.preferred_id() == right.preferred_id()
        && left.runtime_id != right.runtime_id
        && runtime_weapon_set(left.runtime_id).is_some()
        && runtime_weapon_set(right.runtime_id).is_some()
        && deployment_source(left.runtime_id) == deployment_source(right.runtime_id)
}

fn runtime_weapon_set(runtime_id: u32) -> Option<u32> {
    // The old pair reader also accepted the high source flag. Keep that flag
    // in the source identity; only the known set index is normalized.
    (runtime_id & 0x7F)
        .checked_sub(WEAPON_SET_SOURCE)
        .filter(|&index| index < WEAPON_SET_COUNT)
}

fn decode_weapon_set(index: i32) -> Option<u32> {
    u32::try_from(index)
        .ok()
        .filter(|&index| index < WEAPON_SET_COUNT)
}

pub(crate) fn matching_id(left: &str, right: &str) -> bool {
    base_id(left).eq_ignore_ascii_case(base_id(right))
}

fn base_id(id: &str) -> &str {
    match id.len().checked_sub(6) {
        Some(length)
            if id
                .get(length..)
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case("Player")) =>
        {
            &id[..length]
        }
        _ => id,
    }
}

pub(crate) fn skills(process: &Process, probe: &Probe) -> io::Result<Skills> {
    with_player(process, probe, || {
        let actor = component(process, probe.local_player, "Actor")?;
        let active = vector(process, actor + ACTIVE_SKILLS, 16, 256)?;
        let mut entries = Vec::new();
        let mut seen = BTreeSet::new();
        let mut verified_files = BTreeMap::new();
        for entry in active.chunks_exact(16) {
            let address = u64_at(entry, 0) as usize;
            if !valid_ptr(address) {
                return Err(invalid("PoE2 active skill pointer is invalid"));
            }
            let details = process.read_exact::<{ SKILL_COOLDOWN_MS + 4 - SKILL_RUNTIME_ID }>(
                address + SKILL_RUNTIME_ID,
            )?;
            let id = u32_at(&details, 0);
            let grant = u64_at(&details, SKILL_GRANT - SKILL_RUNTIME_ID) as usize;
            // GameHelper ignores engine actions without a player skill grant.
            if grant == 0 || id >> 16 < 0x8000 || !seen.insert(address) {
                continue;
            }
            if !valid_ptr(grant) {
                return Err(invalid("PoE2 skill grant is invalid"));
            }
            let name_ptr = process.read_u64(grant)? as usize;
            if !valid_ptr(name_ptr) {
                return Err(invalid("PoE2 skill ID is unavailable"));
            }
            let name = process.read_utf16_len(name_ptr, 128)?;
            let Some((name, _)) = name.split_once('\0') else {
                return Err(invalid("PoE2 skill ID is unterminated"));
            };
            if !crate::rules::valid_identifier(name) {
                return Err(invalid("PoE2 skill ID is invalid"));
            }
            entries.push(Skill {
                name: name.to_owned(),
                granted_id: granted_skill_id(process, address, &mut verified_files),
                address,
                runtime_id: id,
                has_cooldown: u32_at(&details, SKILL_COOLDOWN_MS - SKILL_RUNTIME_ID) != 0,
            });
        }
        let mut names = BTreeSet::new();
        let duplicate_names = entries
            .iter()
            .any(|entry| !names.insert(base_id(entry.preferred_id()).to_ascii_lowercase()));
        let visible_slots = if duplicate_names {
            super::hotbar::visible_addresses(process, probe, &entries).unwrap_or_default()
        } else {
            BTreeSet::new()
        };
        Ok(Skills {
            entries,
            cooldowns: read_cooldowns(process, actor).ok(),
            weapon_set: current_weapon_set(process, probe),
            visible_slots,
        })
    })
}

fn granted_skill_id(
    process: &Process,
    address: usize,
    files: &mut BTreeMap<usize, &'static str>,
) -> Option<String> {
    let mut row_of = |key, table: &'static str| {
        let data = process.read_exact::<16>(key).ok()?;
        let row = u64_at(&data, 0) as usize;
        let file = u64_at(&data, 8) as usize;
        if !valid_ptr(row) || !valid_ptr(file) {
            return None;
        }
        if let Some(&known) = files.get(&file) {
            return (known == table).then_some(row);
        }
        let data = process.read_exact::<32>(file + 8).ok()?;
        let len = u64_at(&data, 16) as usize;
        let cap = u64_at(&data, 24) as usize;
        let text = u64_at(&data, 0) as usize;
        if len != table.len()
            || len > cap
            || cap > 8192
            || !valid_ptr(text)
            || !process
                .read_utf16_len(text, len)
                .ok()?
                .eq_ignore_ascii_case(table)
        {
            return None;
        }
        files.insert(file, table);
        Some(row)
    };
    let level = row_of(
        address + SKILL_LEVEL_KEY,
        "Data/Balance/GrantedEffectsPerLevel.dat",
    )?;
    let effect = row_of(level, "Data/Balance/GrantedEffects.dat")?;
    let name = process.read_u64(effect).ok()? as usize;
    if !valid_ptr(name) {
        return None;
    }
    let name = process.read_utf16_len(name, 128).ok()?;
    let id = name.split_once('\0')?.0;
    crate::rules::valid_identifier(id).then(|| id.to_owned())
}

pub(crate) fn current_weapon_set(process: &Process, probe: &Probe) -> Option<u32> {
    let stats = component(process, probe.local_player, "Stats").ok()?;
    let index = process
        .read_i32(stats + super::offsets::stats::WEAPON_SET)
        .ok()?;
    decode_weapon_set(index)
}

pub(super) fn read_cooldowns(
    process: &Process,
    actor: usize,
) -> io::Result<BTreeMap<u32, Option<Uses>>> {
    let entries = vector(process, actor + COOLDOWNS, COOLDOWN_STRIDE, 256)?;
    Ok(decode_cooldowns(&entries))
}

fn decode_cooldowns(entries: &[u8]) -> BTreeMap<u32, Option<Uses>> {
    let mut result = BTreeMap::new();
    for entry in entries.chunks_exact(COOLDOWN_STRIDE) {
        let maximum = u32_at(entry, COOLDOWN_MAX);
        let uses = if (1..=128).contains(&maximum) {
            vector_range(&entry[COOLDOWN_USES..], 16, maximum as usize)
                .ok()
                .map(|(_, bytes)| Uses {
                    maximum,
                    remaining: maximum - (bytes / 16) as u32,
                })
        } else {
            None
        };
        // A malformed record only blocks the skill that owns it. Identical
        // duplicate rows are harmless, conflicting rows are unavailable.
        result
            .entry(u32_at(entry, COOLDOWN_RUNTIME_ID))
            .and_modify(|previous| {
                if *previous != uses {
                    *previous = None;
                }
            })
            .or_insert(uses);
    }
    result
}

pub(super) fn deployment_source(runtime_id: u32) -> u32 {
    // Weapon-set variants identify the same creator. Subskill bits remain significant.
    runtime_weapon_set(runtime_id).map_or(runtime_id, |index| runtime_id - index)
}

pub(crate) fn deployment_catalog(
    process: &Process,
    probe: &Probe,
    skills: &Skills,
) -> io::Result<Vec<String>> {
    with_player(process, probe, || {
        let deployments = deployments(process, probe)?;
        let observed: BTreeSet<_> = deployments
            .chunks_exact(DEPLOYMENT_STRIDE)
            .map(|row| deployment_source(u32_at(row, super::offsets::commands::DEPLOYMENT_SOURCE)))
            .collect();
        let keys = probe.data.summons(process, probe.local_player)?;
        let mut names = BTreeSet::new();
        for skill in &skills.entries {
            let creates = super::stats::skill_values(process, skill.address, keys)
                .is_ok_and(|values| values.iter().any(|&value| value > 0));
            if creates || observed.contains(&deployment_source(skill.runtime_id)) {
                names.insert(skill.preferred_id().to_owned());
            }
        }
        Ok(names.into_iter().collect())
    })
}

pub(super) fn deployments(process: &Process, probe: &Probe) -> io::Result<Vec<u8>> {
    let actor = component(process, probe.local_player, "Actor")?;
    vector(process, actor + DEPLOYMENTS, DEPLOYMENT_STRIDE, 512)
}

#[cfg(test)]
mod tests;
