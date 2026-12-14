//! Immutable channel classification through the equipped skill's metadata.
use std::collections::BTreeMap;
use std::io;
use std::time::Instant;

use crate::discovery_cache::DiscoveryCache;
use crate::process::Process;

use super::super::memory::{invalid, read_utf16_z, u64_at, valid_ptr};
use super::super::metadata::foreign_row;
use super::super::offsets::{metadata::*, skills::SKILL_LEVEL_KEY};
use super::Skill;

#[derive(Default)]
pub(crate) struct Cache(BTreeMap<usize, DiscoveryCache<bool>>);

impl Cache {
    pub(crate) fn read(&mut self, process: &Process, skill: &Skill) -> io::Result<bool> {
        let level = row(
            process,
            skill.address + SKILL_LEVEL_KEY,
            "GrantedEffectsPerLevel",
        )?;
        let effect = row(process, level, "GrantedEffects")?;
        if self.0.len() > 512 {
            self.0.clear();
        }
        self.0
            .entry(effect)
            .or_default()
            .get_or_try_init(Instant::now(), || {
                let active = row(
                    process,
                    effect + GRANTED_EFFECT_ACTIVE_SKILL,
                    "ActiveSkills",
                )?;
                let header = process.read_exact::<16>(active + ACTIVE_SKILL_TYPES)?;
                let count = u64_at(&header, 0) as usize;
                let first = u64_at(&header, 8) as usize;
                if count == 0 || count > 128 || !valid_ptr(first) {
                    return Err(invalid("PoE2 skill types unavailable"));
                }
                let mut channelled = false;
                for entry in process.read_bytes(first, count * 16)?.chunks_exact(16) {
                    let tag = foreign_row(process, entry, "Data/Balance/ActiveSkillType.dat")?
                        .ok_or_else(|| invalid("PoE2 skill type is empty"))?;
                    let name = read_utf16_z(process, process.read_u64(tag)? as usize, 128)?;
                    channelled |= channel_type(&name);
                }
                if process.read_exact::<16>(active + ACTIVE_SKILL_TYPES)? != header {
                    return Err(invalid("PoE2 skill types changed"));
                }
                Ok(channelled)
            })
            .copied()
    }
}

fn row(process: &Process, address: usize, table: &str) -> io::Result<usize> {
    foreign_row(
        process,
        &process.read_exact::<16>(address)?,
        &format!("Data/Balance/{table}.dat"),
    )?
    .ok_or_else(|| invalid("PoE2 skill metadata is empty"))
}

fn channel_type(name: &str) -> bool {
    name.eq_ignore_ascii_case("Channel") || name.eq_ignore_ascii_case("EntersReadiedStance")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_channels_and_stance_entry_are_distinct_from_ordinary_readied_attacks() {
        for name in ["Channel", "EntersReadiedStance"] {
            assert!(channel_type(name));
        }
        for name in [
            "ReadiedSkill",
            "Sustained",
            "Attack",
            "Warcry",
            "ChannelSkillCanRequeue",
        ] {
            assert!(!channel_type(name));
        }
    }
    fn put(bytes: &mut [u8], at: usize, value: usize) {
        bytes[at..at + 8].copy_from_slice(&(value as u64).to_le_bytes());
    }
    struct File {
        _name: Vec<u16>,
        bytes: Box<[u8; 64]>,
    }
    impl File {
        fn new(table: &str) -> Self {
            let name: Vec<_> = format!("Data/Balance/{table}.dat").encode_utf16().collect();
            let mut bytes = Box::new([0; 64]);
            put(&mut bytes[..], 8, name.as_ptr() as usize);
            put(&mut bytes[..], 24, name.len());
            put(&mut bytes[..], 32, name.len());
            Self { _name: name, bytes }
        }
        fn address(&self) -> usize {
            self.bytes.as_ptr() as usize
        }
    }
    #[test]
    fn follows_live_skill_foreign_keys_rejects_wrong_tables_and_caches_success() {
        let process = Process::current_for_tests().unwrap();
        let level_file = File::new("GrantedEffectsPerLevel");
        let effect_file = File::new("GrantedEffects");
        let active_file = File::new("ActiveSkills");
        let tag_file = File::new("ActiveSkillType");
        let tag_name: Vec<_> = "EntersReadiedStance\0".encode_utf16().collect();
        let tag = [tag_name.as_ptr() as u64, 0, 0];
        let mut types = [tag.as_ptr() as u64, tag_file.address() as u64];
        let mut active = vec![0; ACTIVE_SKILL_TYPES + 16];
        put(&mut active, ACTIVE_SKILL_TYPES, 1);
        put(&mut active, ACTIVE_SKILL_TYPES + 8, types.as_ptr() as usize);
        let mut effect = vec![0; GRANTED_EFFECT_ACTIVE_SKILL + 16];
        put(
            &mut effect,
            GRANTED_EFFECT_ACTIVE_SKILL,
            active.as_ptr() as usize,
        );
        put(
            &mut effect,
            GRANTED_EFFECT_ACTIVE_SKILL + 8,
            active_file.address(),
        );
        let level = [effect.as_ptr() as u64, effect_file.address() as u64];
        let mut live = vec![0; SKILL_LEVEL_KEY + 16];
        put(&mut live, SKILL_LEVEL_KEY, level.as_ptr() as usize);
        put(&mut live, SKILL_LEVEL_KEY + 8, level_file.address());
        let skill = Skill {
            name: "Example".into(),
            granted_id: None,
            address: live.as_ptr() as usize,
            runtime_id: 1,
            has_cooldown: false,
        };
        let mut cache = Cache::default();
        assert!(cache.read(&process, &skill).unwrap());
        types[1] = active_file.address() as u64;
        assert!(
            cache.read(&process, &skill).unwrap(),
            "immutable discovery is reused"
        );
        assert!(
            Cache::default().read(&process, &skill).is_err(),
            "foreign file identity must match"
        );
        put(&mut active, ACTIVE_SKILL_TYPES, 129);
        assert!(
            Cache::default().read(&process, &skill).is_err(),
            "malformed type lists fail closed"
        );
        std::hint::black_box((types, active, effect, live));
    }
}
