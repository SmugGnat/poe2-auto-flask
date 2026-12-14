//! Display metadata for rule editors. Runtime rules keep the original skill ID.
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::LazyLock;

use poe2_auto_flask::game::Game;
use poe2_auto_flask::poe1::skills::SkillId;

type Catalog = BTreeMap<&'static str, (&'static str, i32)>;

static POE1: LazyLock<Catalog> =
    LazyLock::new(|| load(include_str!("../data/poe1-skill-names.tsv")));
static POE2: LazyLock<Catalog> =
    LazyLock::new(|| load(include_str!("../data/poe2-skill-names.tsv")));

pub(super) fn poe2_ids() -> impl Iterator<Item = &'static str> {
    POE2.keys().copied()
}

fn load(source: &'static str) -> Catalog {
    source
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| {
            let (id, entry) = line.split_once('\t')?;
            let (name, color) = entry.split_once('\t')?;
            Some((id, (name, color.parse().ok()?)))
        })
        .collect()
}

pub(super) fn display(game: Game, id: &str) -> (Cow<'_, str>, i32) {
    let catalog = match game {
        Game::Poe1 => &POE1,
        Game::Poe2 => &POE2,
    };
    let key = id.to_ascii_lowercase();
    let key = match (game, key.as_str()) {
        (Game::Poe2, "runicfortress" | "runicfortressplayer") => "refutationplayer",
        (Game::Poe2, "ceaselessrage" | "ceaselessrageplayer") => "eternalrageplayer",
        (Game::Poe2, "galvanicshardsammo" | "galvanicshardsammoplayer") => {
            "shockburstshardsammoplayer"
        }
        (Game::Poe2, "shockburstroundsammo" | "shockburstroundsammoplayer") => {
            "galvanicroundsammoplayer"
        }
        _ => key.as_str(),
    };
    let metadata = catalog.get(key).or_else(|| {
        if game == Game::Poe2 {
            catalog.get(format!("{key}player").as_str())
        } else {
            None
        }
    });
    if let Some(&(name, color)) = metadata {
        return (Cow::Borrowed(name), color);
    }
    if game == Game::Poe1 {
        if let Some(skill) = SkillId::from_internal_name(id) {
            let color = match skill {
                SkillId::MoltenShell | SkillId::Steelskin | SkillId::ImmortalCall => 1,
                SkillId::BloodRage | SkillId::BladefallOfTrarthus => 2,
                SkillId::BoneOffering | SkillId::SpiritOffering => 3,
                SkillId::Convocation => 4,
                SkillId::Focus => 0,
            };
            return (Cow::Borrowed(skill.label()), color);
        }
    }
    (Cow::Owned(readable_id(id)), 0)
}

fn readable_id(id: &str) -> String {
    let mut result = String::with_capacity(id.len());
    let mut first = true;
    let mut previous_lowercase = false;
    for ch in id.chars() {
        if ch == '_' || ch == '-' {
            first = true;
            previous_lowercase = false;
            continue;
        }
        if first || (previous_lowercase && ch.is_ascii_uppercase()) {
            if !result.is_empty() {
                result.push(' ');
            }
            result.push(ch.to_ascii_uppercase());
        } else {
            result.push(ch);
        }
        first = false;
        previous_lowercase = ch.is_ascii_lowercase();
    }
    if result.is_empty() {
        return id.to_owned();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_display_uses_public_gem_data_and_readable_neutral_fallbacks() {
        for (id, name, color) in [
            ("autoexertion", "Autoexertion", 1),
            ("elementalweakness", "Elemental Weakness", 3),
            ("Frostblink", "Frostblink", 3),
            ("heraldofpurity", "Herald of Purity", 1),
            ("hydrosphere", "Hydrosphere", 3),
            ("molten_shell_barrier", "Molten Shell", 1),
            ("MyUnknownSkill", "My Unknown Skill", 0),
            ("unknown_blessing", "Unknown Blessing", 0),
        ] {
            assert_eq!(display(Game::Poe1, id), (Cow::Borrowed(name), color));
        }
        assert_eq!(
            display(Game::Poe2, "FireballPlayer"),
            ("Fireball".into(), 3)
        );
        assert_eq!(display(Game::Poe1, ""), ("".into(), 0));
    }

    #[test]
    fn poe2_legacy_action_ids_display_the_granted_skill_names() {
        for (action, grant, name) in [
            ("RunicFortress", "RefutationPlayer", "Refutation"),
            ("CeaselessRage", "EternalRagePlayer", "Eternal Rage"),
            (
                "GalvanicShardsAmmoPlayer",
                "ShockburstShardsAmmoPlayer",
                "Shockburst Shards",
            ),
            (
                "ShockburstRoundsAmmoPlayer",
                "GalvanicRoundsAmmoPlayer",
                "Galvanic Rounds",
            ),
        ] {
            assert_eq!(display(Game::Poe2, action), display(Game::Poe2, grant));
            assert_eq!(display(Game::Poe2, grant).0, name);
        }
    }

    #[test]
    fn poe2_new_trap_skills_use_catalog_names() {
        for (id, name, color) in [
            ("ShrapnelTrapThrowPlayer", "Shrapnel Trap", 4),
            ("PoisonTrapThrowPlayer", "Poison Trap", 0),
            ("FreezingTrapThrowPlayer", "Freezing Trap", 0),
        ] {
            assert_eq!(display(Game::Poe2, id), (Cow::Borrowed(name), color));
        }
        assert_eq!(
            display(Game::Poe2, "SupportPoisonSpores"),
            ("Poison Spores".into(), 4)
        );
    }
}
