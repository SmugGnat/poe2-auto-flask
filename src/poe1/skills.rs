//! Read-only PoE1 Actor skill availability probe. Offsets derive from the
//! archived 2026-09 GameHelper snapshot; Molten Shell and Blood Rage were
//! verified in live PoE1 testing, but future game updates may change them.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io;

use crate::entity::resolve_component;
use crate::process::Process;

use super::offsets::{
    ACTIVE_SKILL_TYPES, ACTOR_COOLDOWNS, ACTOR_SKILLS, COOLDOWN_SKILL_ID, COOLDOWN_USES,
    COOLDOWN_VECTOR, GRANTED_EFFECT_ACTIVE_SKILL, SKILL_DETAIL_CANNOT_USE,
    SKILL_DETAIL_GRANTED_ROW, SKILL_DETAIL_ID,
};
use super::{invalid, plausible_ptr, read_player_id, read_ptr, Probe};

const MAX_SKILLS: usize = 128;
const MAX_NAMES: usize = 256;
const NAME_UNITS: usize = 128;
const COOLDOWN_STRIDE: usize = 0x48;

pub(crate) struct DeploymentSkill {
    pub name: String,
    pub packed_id: u32,
    pub source: u16,
    pub tags: Option<SkillTags>,
}

#[derive(Default)]
pub(crate) struct SkillTags {
    pub creates_entity: bool,
    pub warcry: bool,
}

impl DeploymentSkill {
    fn new(name: String, packed_id: u32, tags: Option<SkillTags>) -> Self {
        // Deployment records carry the low word of the Actor's packed
        // skill ID. The ActiveSkills row index identifies the definition.
        Self {
            name,
            packed_id,
            source: packed_id as u16,
            tags,
        }
    }
}

/// Stable PoE1 skill identifier. Adding a skill doesn't add a new scheduler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SkillId {
    MoltenShell,
    BloodRage,
    SpiritOffering,
    BoneOffering,
    Steelskin,
    BladefallOfTrarthus,
    Convocation,
    Focus,
    ImmortalCall,
}

impl SkillId {
    pub fn from_internal_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|skill| skill.matches_internal_name(name))
    }

    pub(super) const ALL: [Self; 9] = [
        Self::MoltenShell,
        Self::BloodRage,
        Self::SpiritOffering,
        Self::BoneOffering,
        Self::Steelskin,
        Self::BladefallOfTrarthus,
        Self::Convocation,
        Self::Focus,
        Self::ImmortalCall,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::MoltenShell => "Molten Shell",
            Self::BloodRage => "Blood Rage",
            Self::SpiritOffering => "Spirit Offering",
            Self::BoneOffering => "Bone Offering",
            Self::Steelskin => "Steelskin",
            Self::BladefallOfTrarthus => "Bladefall of Trarthus",
            Self::Convocation => "Convocation",
            Self::Focus => "Focus",
            Self::ImmortalCall => "Immortal Call",
        }
    }

    fn matches_internal_name(self, name: &str) -> bool {
        match self {
            Self::MoltenShell => {
                name.eq_ignore_ascii_case("MoltenShell")
                    || name.eq_ignore_ascii_case("molten_shell_barrier")
            }
            Self::BloodRage => {
                name.eq_ignore_ascii_case("BloodRage") || name.eq_ignore_ascii_case("blood_rage")
            }
            Self::SpiritOffering => {
                name.eq_ignore_ascii_case("SpiritOffering")
                    || name.eq_ignore_ascii_case("spirit_offering")
            }
            Self::BoneOffering => {
                name.eq_ignore_ascii_case("BoneOffering")
                    || name.eq_ignore_ascii_case("bone_offering")
            }
            Self::Steelskin => {
                name.eq_ignore_ascii_case("QuickGuard")
                    || name.eq_ignore_ascii_case("steelskin")
                    || name.eq_ignore_ascii_case("quick_guard")
            }
            Self::BladefallOfTrarthus => {
                name.eq_ignore_ascii_case("BladefallAltZ")
                    || name.eq_ignore_ascii_case("bladefall_alt_z")
            }
            Self::Convocation => {
                name.eq_ignore_ascii_case("Convocation")
                    || name.eq_ignore_ascii_case("ConvocationOld")
            }
            Self::Focus => name.eq_ignore_ascii_case("Focus"),
            Self::ImmortalCall => {
                name.eq_ignore_ascii_case("ImmortalCall")
                    || name.eq_ignore_ascii_case("immortal_call")
            }
        }
    }

    pub fn is_guard(self) -> bool {
        matches!(
            self,
            Self::MoltenShell | Self::Steelskin | Self::ImmortalCall
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillReadiness {
    NotFound,
    NotUsable,
    /// Multiple Actor entries match the same preset. Refuse to guess which
    /// key/cooldown entry belongs to the configured action.
    Ambiguous,
    Usable,
}

#[derive(Default)]
pub struct SkillCache {
    actor: Option<usize>,
    names: HashMap<usize, String>,
    deployment_rows: HashMap<usize, usize>,
}

struct SkillMatches<K> {
    found: BTreeMap<K, (u32, bool)>,
    ambiguous: BTreeSet<K>,
}

impl<K: Clone + Ord> SkillMatches<K> {
    fn record(&mut self, key: K, data: (u32, bool)) {
        record_match(&mut self.found, &mut self.ambiguous, key, data);
    }
}

pub(crate) struct NamedSkills {
    readiness: BTreeMap<String, SkillReadiness>,
    uses: BTreeMap<String, Option<StoredUses>>,
}

impl NamedSkills {
    pub(crate) fn readiness(&self, name: &str) -> SkillReadiness {
        match named_value(&self.readiness, name) {
            Ok(Some(status)) => status,
            Ok(None) => SkillReadiness::NotFound,
            Err(()) => SkillReadiness::Ambiguous,
        }
    }

    pub(crate) fn uses_remaining(&self, name: &str) -> Option<u32> {
        Some(
            named_value(&self.uses, name)
                .ok()
                .flatten()
                .flatten()?
                .remaining,
        )
    }

    pub(crate) fn skills_with_stored_uses(&self) -> Vec<String> {
        self.uses
            .iter()
            .filter(|(_, uses)| uses.is_some_and(|uses| uses.maximum > 1))
            .map(|(name, _)| name.clone())
            .collect()
    }
}

#[derive(Clone, Copy)]
struct StoredUses {
    maximum: u32,
    remaining: u32,
}

fn named_value<T: Copy>(skills: &BTreeMap<String, T>, name: &str) -> Result<Option<T>, ()> {
    if let Some(alias) = SkillId::from_internal_name(name) {
        let mut matches = skills
            .iter()
            .filter(|(observed, _)| alias.matches_internal_name(observed))
            .map(|(_, state)| *state);
        let first = matches.next();
        if matches.next().is_some() {
            return Err(());
        }
        return Ok(first);
    }
    Ok(skills.get(&name.to_ascii_lowercase()).copied())
}

#[derive(Default)]
struct Cooldowns {
    blocked: HashSet<u32>,
    uses: HashMap<u32, Option<StoredUses>>,
}

impl SkillCache {
    pub fn clear(&mut self) {
        self.actor = None;
        self.names.clear();
        self.deployment_rows.clear();
    }

    /// Presentation only. A detected skill is present even when the game
    /// marks it unusable or more than one entry matches the preset.
    pub(crate) fn sample_present(
        &mut self,
        process: &Process,
        probe: &Probe,
    ) -> io::Result<BTreeSet<SkillId>> {
        let wanted = BTreeSet::from(SkillId::ALL);
        let (_, matches) = self.scan_matches(process, probe, true, |name, data, _, results| {
            for &id in &wanted {
                if id.matches_internal_name(name) {
                    results.record(id, data);
                }
            }
        })?;
        Ok(matches.found.into_keys().collect())
    }

    fn scan_matches<K: Clone + Ord>(
        &mut self,
        process: &Process,
        probe: &Probe,
        verify_snapshot: bool,
        mut collect: impl FnMut(&str, (u32, bool), usize, &mut SkillMatches<K>),
    ) -> io::Result<(usize, SkillMatches<K>)> {
        if read_player_id(process, probe.local_player)? != probe.player_id {
            self.clear();
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "PoE1 player identity changed",
            ));
        }
        let actor = match self.actor {
            Some(addr) => addr,
            None => {
                let addr = resolve_component(process, probe.local_player, "Actor")
                    .ok_or_else(|| invalid("PoE1 player Actor component unavailable"))?;
                self.actor = Some(addr);
                addr
            }
        };
        let header = process.read_bytes(actor + ACTOR_SKILLS, 16)?;
        let first = u64_at(&header, 0) as usize;
        let count = vector_count(first, u64_at(&header, 8) as usize, 16, MAX_SKILLS)?;
        let list = if count == 0 {
            Vec::new()
        } else {
            process.read_bytes(first, count * 16)?
        };

        // Game skill ID and the Actor's base unusable flag. The static
        // definition name is cached across ticks, not the live usability.
        let mut matches = SkillMatches {
            found: BTreeMap::new(),
            ambiguous: BTreeSet::new(),
        };
        for entry in list.chunks_exact(16) {
            let details_ptr = u64_at(entry, 0) as usize;
            if !plausible_ptr(details_ptr) {
                return Err(invalid("PoE1 ActiveSkill pointer invalid"));
            }
            let details = process.read_bytes(details_ptr, SKILL_DETAIL_CANNOT_USE + 1)?;
            let row = u64_at(&details, SKILL_DETAIL_GRANTED_ROW) as usize;
            if row == 0 {
                continue;
            }
            if !plausible_ptr(row) {
                return Err(invalid("PoE1 ActiveSkill definition pointer invalid"));
            }
            if !self.names.contains_key(&row) {
                if self.names.len() >= MAX_NAMES {
                    self.names.clear();
                }
                let p1 = read_ptr(process, row)?;
                let name_ptr = read_ptr(process, p1)?;
                let name = read_name(process, name_ptr)?;
                self.names.insert(row, name);
            }
            let name = self.names.get(&row).expect("skill name was resolved");
            collect(
                name,
                (
                    u32_at(&details, SKILL_DETAIL_ID),
                    details[SKILL_DETAIL_CANNOT_USE] != 0,
                ),
                row,
                &mut matches,
            );
        }

        if verify_snapshot
            && (process.read_bytes(actor + ACTOR_SKILLS, 16)? != header
                || read_player_id(process, probe.local_player)? != probe.player_id)
        {
            self.clear();
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "PoE1 player or skill list changed during detection",
            ));
        }
        Ok((actor, matches))
    }

    /// Inspect the character's Actor skill list once for all requested
    /// presets, then read cooldowns for skills that may be usable.
    pub fn sample_many(
        &mut self,
        process: &Process,
        probe: &Probe,
        requested: &[SkillId],
    ) -> io::Result<BTreeMap<SkillId, SkillReadiness>> {
        self.sample_matching(
            process,
            probe,
            requested.iter().copied().collect(),
            |id, name| id.matches_internal_name(name),
            false,
        )
    }

    /// Keep the game's identifier spelling for the on-demand UI catalog.
    pub(crate) fn sample_ids(
        &mut self,
        process: &Process,
        probe: &Probe,
    ) -> io::Result<Vec<String>> {
        let mut names = BTreeMap::new();
        self.scan_matches::<()>(process, probe, true, |name, _, _, _| {
            names
                .entry(name.to_ascii_lowercase())
                .or_insert_with(|| name.to_owned());
        })?;
        Ok(names.into_values().collect())
    }

    pub(crate) fn sample_named(
        &mut self,
        process: &Process,
        probe: &Probe,
    ) -> io::Result<NamedSkills> {
        let (actor, matches) =
            self.scan_matches(process, probe, true, |name, data, _, results| {
                results.record(name.to_ascii_lowercase(), data);
            })?;
        let wanted = matches.found.keys().cloned().collect();
        let cooldowns = self.sample_cooldowns(process, actor, &matches, true)?;
        let readiness = classify(
            &wanted,
            &matches.found,
            &matches.ambiguous,
            &cooldowns.blocked,
        );
        let uses = matches
            .found
            .into_iter()
            .map(|(name, (id, _))| {
                let remaining = (!matches.ambiguous.contains(&name))
                    .then(|| cooldowns.uses.get(&id).copied().flatten())
                    .flatten();
                (name, remaining)
            })
            .collect();
        Ok(NamedSkills { readiness, uses })
    }

    fn sample_matching<K: Clone + Ord>(
        &mut self,
        process: &Process,
        probe: &Probe,
        wanted: BTreeSet<K>,
        matches_name: impl Fn(&K, &str) -> bool,
        verify_snapshot: bool,
    ) -> io::Result<BTreeMap<K, SkillReadiness>> {
        if wanted.is_empty() {
            return Ok(BTreeMap::new());
        }
        if wanted.len() > MAX_SKILLS {
            return Err(invalid("PoE1 requested skill count exceeds limit"));
        }
        let (actor, matches) =
            self.scan_matches(process, probe, verify_snapshot, |name, data, _, results| {
                for id in &wanted {
                    if matches_name(id, name) {
                        results.record(id.clone(), data);
                    }
                }
            })?;
        let cooldowns = self.sample_cooldowns(process, actor, &matches, false)?;
        Ok(classify(
            &wanted,
            &matches.found,
            &matches.ambiguous,
            &cooldowns.blocked,
        ))
    }

    pub(crate) fn sample_deployment_skills(
        &mut self,
        process: &Process,
        probe: &Probe,
        read_types: bool,
    ) -> io::Result<Vec<DeploymentSkill>> {
        let mut skills = Vec::new();
        self.scan_matches::<()>(process, probe, true, |name, (id, _), row, _| {
            skills.push((name.to_owned(), id, row));
        })?;
        if !read_types {
            return Ok(skills
                .into_iter()
                .map(|(name, id, _)| DeploymentSkill::new(name, id, None))
                .collect());
        }
        if self.deployment_rows.len() + skills.len() > MAX_NAMES {
            self.deployment_rows.clear();
        }
        Ok(skills
            .into_iter()
            .map(|(name, id, row)| {
                let active_row = self.deployment_rows.get(&row).copied().or_else(|| {
                    let effect = read_ptr(process, row).ok()?;
                    let active_row =
                        read_ptr(process, effect + GRANTED_EFFECT_ACTIVE_SKILL).ok()?;
                    self.deployment_rows.insert(row, active_row);
                    Some(active_row)
                });
                let tags = active_row.and_then(|row| read_skill_tags(process, row).ok());
                DeploymentSkill::new(name, id, tags)
            })
            .collect())
    }

    fn sample_cooldowns<K: Clone + Ord>(
        &self,
        process: &Process,
        actor: usize,
        matches: &SkillMatches<K>,
        include_uses: bool,
    ) -> io::Result<Cooldowns> {
        let mut ids = HashMap::new();
        for (name, &(id, unavailable)) in &matches.found {
            if !matches.ambiguous.contains(name) && (include_uses || !unavailable) {
                *ids.entry(id).or_insert(false) |= !unavailable;
            }
        }
        let mut cooldowns = Cooldowns::default();
        if ids.is_empty() {
            return Ok(cooldowns);
        }

        let records = match read_cooldowns(process, actor) {
            Ok(records) => records,
            Err(_) if ids.values().all(|&needs_readiness| !needs_readiness) => {
                return Ok(cooldowns)
            }
            Err(error) => return Err(error),
        };
        for record in records.chunks_exact(COOLDOWN_STRIDE) {
            let id = u32_at(record, COOLDOWN_SKILL_ID);
            let Some(&needs_readiness) = ids.get(&id) else {
                continue;
            };
            let max_uses = u32_at(record, COOLDOWN_USES);
            let first = u64_at(record, COOLDOWN_VECTOR) as usize;
            let last = u64_at(record, COOLDOWN_VECTOR + 8) as usize;
            let active = vector_count(first, last, 16, MAX_SKILLS);
            if include_uses {
                let remaining = active
                    .as_ref()
                    .ok()
                    .and_then(|&active| uses_remaining(max_uses, active))
                    .map(|remaining| StoredUses {
                        maximum: max_uses,
                        remaining,
                    });
                cooldowns
                    .uses
                    .entry(id)
                    .and_modify(|previous| *previous = None)
                    .or_insert(remaining);
            }
            if needs_readiness && (active? >= max_uses as usize) {
                cooldowns.blocked.insert(id);
            }
        }
        Ok(cooldowns)
    }
}

fn uses_remaining(max_uses: u32, recovering: usize) -> Option<u32> {
    if !(1..=MAX_SKILLS as u32).contains(&max_uses) {
        return None;
    }
    max_uses.checked_sub(u32::try_from(recovering).ok()?)
}

fn read_cooldowns(process: &Process, actor: usize) -> io::Result<Vec<u8>> {
    let header = process.read_bytes(actor + ACTOR_COOLDOWNS, 16)?;
    let first = u64_at(&header, 0) as usize;
    let count = vector_count(
        first,
        u64_at(&header, 8) as usize,
        COOLDOWN_STRIDE,
        MAX_SKILLS,
    )?;
    if count == 0 {
        Ok(Vec::new())
    } else {
        process.read_bytes(first, count * COOLDOWN_STRIDE)
    }
}

fn read_skill_tags(process: &Process, row: usize) -> io::Result<SkillTags> {
    let types = process.read_bytes(row + ACTIVE_SKILL_TYPES, 16)?;
    let count = u64_at(&types, 0) as usize;
    let first = u64_at(&types, 8) as usize;
    let mut tags = SkillTags::default();
    if count == 0 {
        return Ok(tags);
    }
    if count > 128 || !plausible_ptr(first) {
        return Err(invalid("PoE1 ActiveSkills type list invalid"));
    }
    for entry in process.read_bytes(first, count * 16)?.chunks_exact(16) {
        let tag = u64_at(entry, 0) as usize;
        let name = read_name(process, read_ptr(process, tag)?)?;
        tags.creates_entity |=
            name.eq_ignore_ascii_case("CreatesMinion") || name.eq_ignore_ascii_case("SummonsTotem");
        tags.warcry |= name.eq_ignore_ascii_case("Warcry");
    }
    Ok(tags)
}

/// Keep duplicate detection local to a preset: a duplicated Blood Rage
/// must never suppress a distinct, unambiguous Molten Shell.
fn record_match<K: Clone + Ord>(
    found: &mut BTreeMap<K, (u32, bool)>,
    ambiguous: &mut BTreeSet<K>,
    skill: K,
    observed: (u32, bool),
) {
    if found.insert(skill.clone(), observed).is_some() {
        ambiguous.insert(skill);
    }
}

/// Small pure resolution function: matches and cooldowns are collected
/// once; every requested preset receives its independent status.
fn classify<K: Clone + Ord>(
    wanted: &BTreeSet<K>,
    found: &BTreeMap<K, (u32, bool)>,
    ambiguous: &BTreeSet<K>,
    blocked: &HashSet<u32>,
) -> BTreeMap<K, SkillReadiness> {
    wanted
        .iter()
        .map(|id| {
            let status = match found.get(id) {
                _ if ambiguous.contains(id) => SkillReadiness::Ambiguous,
                None => SkillReadiness::NotFound,
                Some((_, true)) => SkillReadiness::NotUsable,
                Some((game_id, false)) if blocked.contains(game_id) => SkillReadiness::NotUsable,
                Some(_) => SkillReadiness::Usable,
            };
            (id.clone(), status)
        })
        .collect()
}

fn read_name(process: &Process, address: usize) -> io::Result<String> {
    let bytes = process.read_bytes(address, NAME_UNITS * 2)?;
    let mut units = Vec::with_capacity(32);
    let mut terminated = false;
    for pair in bytes.chunks_exact(2) {
        let ch = u16::from_le_bytes([pair[0], pair[1]]);
        if ch == 0 {
            terminated = true;
            break;
        }
        units.push(ch);
    }
    if !terminated {
        return Err(invalid("PoE1 skill name is unterminated"));
    }
    let name = String::from_utf16(&units).map_err(|_| invalid("PoE1 skill name invalid UTF-16"))?;
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err(invalid("PoE1 skill name is invalid"));
    }
    Ok(name)
}

fn vector_count(first: usize, last: usize, stride: usize, max: usize) -> io::Result<usize> {
    if first == 0 && last == 0 {
        return Ok(0);
    }
    if !plausible_ptr(first) || last < first || (last - first) % stride != 0 {
        return Err(invalid("PoE1 skill vector malformed"));
    }
    let count = (last - first) / stride;
    if count > max {
        return Err(invalid("PoE1 skill vector exceeds limit"));
    }
    Ok(count)
}

fn u64_at(data: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(
        data[offset..offset + 8]
            .try_into()
            .expect("bounded pointer"),
    )
}
fn u32_at(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(
        data[offset..offset + 4]
            .try_into()
            .expect("bounded integer"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn available_skill_uses_distinguish_full_exhausted_and_invalid_cooldowns() {
        assert_eq!(uses_remaining(3, 0), Some(3));
        assert_eq!(uses_remaining(3, 1), Some(2));
        assert_eq!(uses_remaining(3, 3), Some(0));
        assert_eq!(uses_remaining(3, 4), None);
        assert_eq!(uses_remaining(0, 0), None);
        let skills = NamedSkills {
            readiness: BTreeMap::new(),
            uses: BTreeMap::from([
                (
                    "flamedash".into(),
                    Some(StoredUses {
                        maximum: 3,
                        remaining: 0,
                    }),
                ),
                (
                    "rallyingcry".into(),
                    Some(StoredUses {
                        maximum: 1,
                        remaining: 1,
                    }),
                ),
                ("bloodrage".into(), None),
            ]),
        };
        assert_eq!(skills.skills_with_stored_uses(), ["flamedash"]);
        assert_eq!(skills.uses_remaining("FlameDash"), Some(0));
    }

    #[test]
    fn deployment_sources_use_the_low_word_of_the_packed_actor_skill_id() {
        let skill =
            DeploymentSkill::new("SummonHarbingerOfBrutalityUber".into(), 0xf212_a397, None);
        assert_eq!(skill.source, 0xa397);
    }

    #[test]
    fn molten_shell_is_matched_exactly_not_vaal_variant() {
        assert!(SkillId::MoltenShell.matches_internal_name("MoltenShell"));
        assert!(SkillId::MoltenShell.matches_internal_name("molten_shell_barrier"));
        assert!(!SkillId::MoltenShell.matches_internal_name("VaalMoltenShell"));
        assert!(!SkillId::MoltenShell.matches_internal_name("molten_shell_shield"));
    }

    #[test]
    fn blood_rage_uses_an_exact_name_not_a_similar_skill() {
        assert!(SkillId::BloodRage.matches_internal_name("BloodRage"));
        assert!(SkillId::BloodRage.matches_internal_name("blood_rage"));
        assert!(!SkillId::BloodRage.matches_internal_name("blood_rage_leech"));
    }

    #[test]
    fn new_presets_match_only_their_published_skill_identifiers() {
        for name in ["QuickGuard", "steelskin", "quick_guard"] {
            assert!(SkillId::Steelskin.matches_internal_name(name));
        }
        for name in ["BladefallAltZ", "bladefall_alt_z"] {
            assert!(SkillId::BladefallOfTrarthus.matches_internal_name(name));
        }
        for name in [
            "Bladefall",
            "BladefallAltX",
            "BladefallAltY",
            "BladefallAltMercenary",
            "righteous_blades",
        ] {
            assert!(!SkillId::BladefallOfTrarthus.matches_internal_name(name));
        }
        assert!(!SkillId::Steelskin.matches_internal_name("VaalQuickGuard"));
    }

    #[test]
    fn immortal_call_matches_current_skill_names_and_not_vaal_or_buff_names() {
        for name in ["ImmortalCall", "immortal_call"] {
            assert!(SkillId::ImmortalCall.matches_internal_name(name));
        }
        for name in [
            "VaalImmortalCall",
            "vaal_immortal_call",
            "mortal_call",
            "ImmortalCallTotem",
        ] {
            assert!(!SkillId::ImmortalCall.matches_internal_name(name));
        }
        let wanted = BTreeSet::from([SkillId::ImmortalCall]);
        let found = BTreeMap::from([(SkillId::ImmortalCall, (42, false))]);
        assert_eq!(
            classify(&wanted, &found, &BTreeSet::new(), &HashSet::from([42]))
                [&SkillId::ImmortalCall],
            SkillReadiness::NotUsable
        );
        assert_eq!(
            classify(&wanted, &found, &BTreeSet::new(), &HashSet::new())[&SkillId::ImmortalCall],
            SkillReadiness::Usable
        );
        assert!(SkillId::ImmortalCall.is_guard());
    }

    #[test]
    fn focus_matches_the_granted_action_without_matching_the_trigger_support() {
        assert!(SkillId::Focus.matches_internal_name("Focus"));
        assert!(SkillId::Focus.matches_internal_name("focus"));
        assert!(!SkillId::Focus.matches_internal_name("SupportTriggerSpellFromHelmet"));
        assert!(!SkillId::Focus.matches_internal_name("ElementalFocus"));
    }

    #[test]
    fn convocation_matches_current_and_legacy_gems_and_respects_cooldown() {
        for name in ["Convocation", "convocation", "ConvocationOld"] {
            assert!(SkillId::Convocation.matches_internal_name(name));
        }
        for name in ["VaalConvocation", "ConvocationTotem", "MinionRecall"] {
            assert!(!SkillId::Convocation.matches_internal_name(name));
        }
        let wanted = BTreeSet::from([SkillId::Convocation]);
        let found = BTreeMap::from([(SkillId::Convocation, (42, false))]);
        let statuses = classify(&wanted, &found, &BTreeSet::new(), &HashSet::from([42]));
        assert_eq!(statuses[&SkillId::Convocation], SkillReadiness::NotUsable);
        let statuses = classify(&wanted, &found, &BTreeSet::new(), &HashSet::new());
        assert_eq!(statuses[&SkillId::Convocation], SkillReadiness::Usable);
    }

    #[test]
    fn offering_skill_matches_only_its_own_internal_name() {
        assert!(SkillId::SpiritOffering.matches_internal_name("SpiritOffering"));
        assert!(SkillId::SpiritOffering.matches_internal_name("spirit_offering"));
        assert!(!SkillId::SpiritOffering.matches_internal_name("FleshOffering"));
        assert!(!SkillId::SpiritOffering.matches_internal_name("VaalSpiritOffering"));
        assert!(SkillId::BoneOffering.matches_internal_name("BoneOffering"));
        assert!(SkillId::BoneOffering.matches_internal_name("bone_offering"));
        assert!(!SkillId::BoneOffering.matches_internal_name("SpiritOffering"));
    }

    #[test]
    fn one_snapshot_classifies_multiple_requested_skills() {
        let requested = BTreeSet::from([SkillId::MoltenShell, SkillId::BloodRage]);
        let found = BTreeMap::from([
            (SkillId::MoltenShell, (3u32, false)),
            (SkillId::BloodRage, (8u32, false)),
        ]);
        let snapshot = classify(&requested, &found, &BTreeSet::new(), &HashSet::from([3u32]));
        assert_eq!(snapshot[&SkillId::MoltenShell], SkillReadiness::NotUsable);
        assert_eq!(snapshot[&SkillId::BloodRage], SkillReadiness::Usable);
        let absent = classify(
            &requested,
            &BTreeMap::new(),
            &BTreeSet::new(),
            &HashSet::new(),
        );
        assert_eq!(absent[&SkillId::MoltenShell], SkillReadiness::NotFound);
        assert_eq!(absent[&SkillId::BloodRage], SkillReadiness::NotFound);
    }

    #[test]
    fn duplicated_skill_fails_closed_without_poisoning_other_requested_skills() {
        let wanted = BTreeSet::from([SkillId::MoltenShell, SkillId::BloodRage]);
        let mut found = BTreeMap::new();
        let mut ambiguous = BTreeSet::new();
        record_match(&mut found, &mut ambiguous, SkillId::MoltenShell, (3, false));
        record_match(&mut found, &mut ambiguous, SkillId::BloodRage, (8, false));
        record_match(&mut found, &mut ambiguous, SkillId::BloodRage, (9, true));

        let statuses = classify(&wanted, &found, &ambiguous, &HashSet::new());
        assert_eq!(statuses[&SkillId::MoltenShell], SkillReadiness::Usable);
        assert_eq!(statuses[&SkillId::BloodRage], SkillReadiness::Ambiguous);
        // Even if cooldown entries use different IDs, ambiguous entries are
        // denied, and the unambiguous skill retains its own cooldown state.
        let cooling = classify(&wanted, &found, &ambiguous, &HashSet::from([3u32]));
        assert_eq!(cooling[&SkillId::MoltenShell], SkillReadiness::NotUsable);
        assert_eq!(cooling[&SkillId::BloodRage], SkillReadiness::Ambiguous);
    }

    #[test]
    fn skill_vectors_are_bounded_and_aligned() {
        assert_eq!(vector_count(0, 0, 16, 128).unwrap(), 0);
        assert_eq!(vector_count(0x10000, 0x10030, 16, 128).unwrap(), 3);
        assert!(vector_count(0x10000, 0x10031, 16, 128).is_err());
        assert!(vector_count(0x10000, 0x20000, 16, 128).is_err());
    }
}
