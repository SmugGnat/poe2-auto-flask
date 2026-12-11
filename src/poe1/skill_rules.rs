//! Skill-preset definitions and pure condition evaluation for PoE1.
//! No game-memory calls, input dispatch or scheduling belong here.
use std::collections::BTreeMap;
use std::io;
use std::time::{Duration, Instant};

use crate::game_state::LiveVitals;
use crate::input::KeyBinding;

use super::buffs::{EffectsSnapshot, BONE_OFFERING_BUFF};
use super::config::{Poe1SkillsConfig, BONE_OFFERING_PATH, SPIRIT_OFFERING_PATH};
use super::nearby::NearbySnapshot;
use super::skills::{SkillId, SkillReadiness};

pub const MOLTEN_SHELL_BUFF: &str = "molten_shell_shield";
pub const BLOOD_RAGE_BUFF: &str = "blood_rage";
/// Active effects published in PoEDB's Steelskin and Bladefall of Trarthus data.
pub const STEELSKIN_BUFF: &str = "quick_guard";
/// Current damage-reduction effect; the older immunity effect is immortal_call.
pub const IMMORTAL_CALL_BUFF: &str = "mortal_call";
pub const BLADEFALL_OF_TRARTHUS_BUFF: &str = "righteous_blades";
/// Focused buff definition in the game data, distinct from the has_focus stat.
pub const FOCUS_BUFF: &str = "focus";
/// Verified in the player's PoE1 Buffs snapshot during live Spirit Offering.
pub const SPIRIT_OFFERING_BUFF: &str = "offering_spirit";
const MIN_ATTEMPT_GAP: Duration = Duration::from_secs(1);
const CONVOCATION_RECAST_GAP: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Condition {
    LifeOrShieldAtOrBelow { life: u8, shield: u8 },
    LifeAtOrAbove(u8),
    BuffAbsent(&'static str),
    NearbyMonsters { radius: u16, minimum_count: u16 },
    NearbyCorpses { radius: u16, minimum_count: u16 },
    SkillUsable,
}

#[derive(Debug, Clone)]
pub struct SkillRule {
    pub id: SkillId,
    pub key: KeyBinding,
    pub conditions: Vec<Condition>,
}

/// Presets define their own conditions; not every skill needs a resource gate.
pub fn configured_rules(config: &Poe1SkillsConfig) -> io::Result<Vec<SkillRule>> {
    let mut rules = Vec::new();
    let molten = &config.molten_shell;
    if molten.enabled {
        rules.push(SkillRule {
            id: SkillId::MoltenShell,
            key: molten.binding()?,
            conditions: guard_conditions(molten.threshold_percent, molten.shield_threshold_percent),
        });
    }
    let blood = &config.blood_rage;
    if blood.enabled {
        let mut conditions = vec![
            Condition::LifeAtOrAbove(blood.min_life_percent),
            Condition::BuffAbsent(BLOOD_RAGE_BUFF),
        ];
        if blood.require_nearby_monsters {
            conditions.push(Condition::NearbyMonsters {
                radius: blood.nearby_radius,
                minimum_count: blood.nearby_minimum_count,
            });
        }
        conditions.push(Condition::SkillUsable);
        rules.push(SkillRule {
            id: SkillId::BloodRage,
            key: blood.binding()?,
            conditions,
        });
    }
    for (id, settings, path, buff) in [
        (
            SkillId::SpiritOffering,
            &config.spirit_offering,
            SPIRIT_OFFERING_PATH,
            SPIRIT_OFFERING_BUFF,
        ),
        (
            SkillId::BoneOffering,
            &config.bone_offering,
            BONE_OFFERING_PATH,
            BONE_OFFERING_BUFF,
        ),
    ] {
        if settings.enabled {
            rules.push(SkillRule {
                id,
                key: settings.binding(path)?,
                conditions: vec![
                    Condition::BuffAbsent(buff),
                    Condition::NearbyCorpses {
                        radius: settings.nearby_radius,
                        minimum_count: settings.nearby_minimum_count,
                    },
                    Condition::SkillUsable,
                ],
            });
        }
    }
    let steel = &config.steelskin;
    if steel.enabled {
        rules.push(SkillRule {
            id: SkillId::Steelskin,
            key: steel.binding()?,
            conditions: guard_conditions(steel.threshold_percent, steel.shield_threshold_percent),
        });
    }
    let call = &config.immortal_call;
    if call.enabled {
        rules.push(SkillRule {
            id: SkillId::ImmortalCall,
            key: call.binding()?,
            conditions: guard_conditions(call.threshold_percent, call.shield_threshold_percent),
        });
    }
    let bladefall = &config.bladefall_of_trarthus;
    if bladefall.enabled {
        rules.push(SkillRule {
            id: SkillId::BladefallOfTrarthus,
            key: bladefall.binding()?,
            conditions: vec![
                Condition::BuffAbsent(BLADEFALL_OF_TRARTHUS_BUFF),
                Condition::SkillUsable,
            ],
        });
    }
    let convocation = &config.convocation;
    if convocation.enabled {
        rules.push(SkillRule {
            id: SkillId::Convocation,
            key: convocation.binding()?,
            conditions: vec![Condition::SkillUsable],
        });
    }
    let focus = &config.focus;
    if focus.enabled {
        rules.push(SkillRule {
            id: SkillId::Focus,
            key: focus.binding()?,
            conditions: vec![
                Condition::LifeOrShieldAtOrBelow {
                    life: focus.threshold_percent,
                    shield: focus.shield_threshold_percent,
                },
                Condition::BuffAbsent(FOCUS_BUFF),
                Condition::SkillUsable,
            ],
        });
    }
    Ok(rules)
}

fn guard_conditions(life: u8, shield: u8) -> Vec<Condition> {
    vec![
        Condition::LifeOrShieldAtOrBelow { life, shield },
        Condition::BuffAbsent(MOLTEN_SHELL_BUFF),
        Condition::BuffAbsent(STEELSKIN_BUFF),
        Condition::BuffAbsent(IMMORTAL_CALL_BUFF),
        Condition::SkillUsable,
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleDecision {
    InvalidVitals,
    GuardThresholdsNotMet,
    LifeBelowThreshold,
    AlreadyActive,
    NotEnoughNearbyMonsters,
    NotEnoughNearbyCorpses,
    SkillUnavailable,
    SkillNotUsable,
    Eligible,
}

pub fn preconditions_met(rule: &SkillRule, vitals: LiveVitals) -> bool {
    rule.conditions.iter().all(|condition| match condition {
        Condition::LifeOrShieldAtOrBelow { life, shield } => {
            guard_trigger(vitals, *life, *shield).is_some()
        }
        Condition::LifeAtOrAbove(threshold) => life_at_or_above(vitals, *threshold),
        Condition::BuffAbsent(_)
        | Condition::NearbyMonsters { .. }
        | Condition::NearbyCorpses { .. }
        | Condition::SkillUsable => true,
    })
}

/// Only observations already in this tick's snapshot are checked here.
/// Expensive Actor skill reads are not requested if these conditions fail.
pub fn observations_allow(rule: &SkillRule, vitals: LiveVitals, effects: &EffectsSnapshot) -> bool {
    let max = vitals.health.usable_max();
    if vitals.health.current <= 0 || max <= 0 || vitals.health.current > max {
        return false;
    }
    rule.conditions.iter().all(|condition| match *condition {
        Condition::LifeOrShieldAtOrBelow { life, shield } => {
            guard_trigger(vitals, life, shield).is_some()
        }
        Condition::LifeAtOrAbove(threshold) => life_at_or_above(vitals, threshold),
        Condition::NearbyMonsters { .. } | Condition::NearbyCorpses { .. } => true,
        Condition::BuffAbsent(name) => !effects
            .effects
            .iter()
            .any(|effect| buff_present(effect, name)),
        Condition::SkillUsable => true,
    })
}

/// Evaluate proximity conditions from the existing cached monster census.
/// Unknown/unavailable nearby state never authorizes a gated skill.
pub fn nearby_conditions_met(rule: &SkillRule, nearby: Option<&NearbySnapshot>) -> bool {
    rule.conditions.iter().all(|condition| match *condition {
        Condition::NearbyMonsters {
            radius,
            minimum_count,
        } => {
            (1..=150).contains(&radius)
                && (1..=512).contains(&minimum_count)
                && nearby.is_some_and(|snapshot| {
                    snapshot
                        .counts_at(f32::from(radius))
                        .into_iter()
                        .sum::<usize>()
                        >= usize::from(minimum_count)
                })
        }
        Condition::NearbyCorpses {
            radius,
            minimum_count,
        } => {
            (1..=150).contains(&radius)
                && (1..=512).contains(&minimum_count)
                && nearby.is_some_and(|snapshot| {
                    snapshot.corpses_at(f32::from(radius)) >= usize::from(minimum_count)
                })
        }
        _ => true,
    })
}

pub fn requires_nearby(rule: &SkillRule) -> bool {
    rule.conditions.iter().any(|condition| {
        matches!(
            condition,
            Condition::NearbyMonsters { .. } | Condition::NearbyCorpses { .. }
        )
    })
}

pub fn evaluate(
    rule: &SkillRule,
    vitals: LiveVitals,
    effects: &EffectsSnapshot,
    nearby: Option<&NearbySnapshot>,
    readiness: Option<SkillReadiness>,
) -> RuleDecision {
    let max = vitals.health.usable_max();
    let current = vitals.health.current;
    if current <= 0 || max <= 0 || current > max {
        return RuleDecision::InvalidVitals;
    }
    for condition in &rule.conditions {
        match *condition {
            Condition::LifeAtOrAbove(threshold) => {
                if !(1..=100).contains(&threshold) {
                    return RuleDecision::InvalidVitals;
                }
                if !life_at_or_above(vitals, threshold) {
                    return RuleDecision::LifeBelowThreshold;
                }
            }
            Condition::LifeOrShieldAtOrBelow { life, shield } => {
                if life > 99 || shield > 99 || (life == 0 && shield == 0) {
                    return RuleDecision::InvalidVitals;
                }
                if guard_trigger(vitals, life, shield).is_none() {
                    return RuleDecision::GuardThresholdsNotMet;
                }
            }
            Condition::NearbyMonsters { .. } => {
                if !nearby_conditions_met(rule, nearby) {
                    return RuleDecision::NotEnoughNearbyMonsters;
                }
            }
            Condition::NearbyCorpses { .. } => {
                if !nearby_conditions_met(rule, nearby) {
                    return RuleDecision::NotEnoughNearbyCorpses;
                }
            }
            Condition::BuffAbsent(name) => {
                if effects
                    .effects
                    .iter()
                    .any(|effect| buff_present(effect, name))
                {
                    return RuleDecision::AlreadyActive;
                }
            }
            Condition::SkillUsable => match readiness {
                Some(SkillReadiness::Usable) => {}
                Some(SkillReadiness::NotUsable) => return RuleDecision::SkillNotUsable,
                Some(SkillReadiness::Ambiguous | SkillReadiness::NotFound) | None => {
                    return RuleDecision::SkillUnavailable;
                }
            },
        }
    }
    RuleDecision::Eligible
}

/// These effects block input while their buff entry is present.
/// Other timed buff rules retain their original duration semantics.
fn buff_present(effect: &super::buffs::Effect, name: &str) -> bool {
    effect.name == name
        && (matches!(
            name,
            SPIRIT_OFFERING_BUFF | BONE_OFFERING_BUFF | BLADEFALL_OF_TRARTHUS_BUFF | FOCUS_BUFF
        ) || !effect.time_left.is_finite()
            || effect.time_left >= 0.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GuardTrigger {
    Life,
    Shield,
}

fn guard_trigger(vitals: LiveVitals, life: u8, shield: u8) -> Option<GuardTrigger> {
    let health = vitals.health;
    if life > 99
        || shield > 99
        || !health.looks_valid()
        || health.current <= 0
        || health.current > health.usable_max()
    {
        return None;
    }
    if life_at_or_below(vitals, life) {
        return Some(GuardTrigger::Life);
    }
    let pool = vitals.energy_shield?;
    let max = pool.usable_max();
    (shield > 0
        && pool.looks_valid()
        && max > 0
        && pool.current >= 0
        && pool.current <= max
        && i64::from(pool.current) * 100 <= i64::from(max) * i64::from(shield))
    .then_some(GuardTrigger::Shield)
}

/// Prefer a Life-triggered Guard over a Shield-triggered Guard using fresh
/// preflight vitals. Only Guard positions change; unrelated skills keep order.
pub fn prioritize_guard_skills(rules: &mut [SkillRule], vitals: LiveVitals) {
    let triggered_by_life = |rule: &SkillRule| {
        rule.conditions.iter().any(|condition| match *condition {
            Condition::LifeOrShieldAtOrBelow { life, shield } => {
                guard_trigger(vitals, life, shield) == Some(GuardTrigger::Life)
            }
            _ => false,
        })
    };
    for index in 0..rules.len() {
        if !rules[index].id.is_guard() || !triggered_by_life(&rules[index]) {
            continue;
        }
        // Move this Life candidate past preceding Shield candidates, using
        // only Guard positions. Preserve the order within each trigger group.
        let mut current = index;
        while let Some(previous) = (0..current).rfind(|&i| rules[i].id.is_guard()) {
            if triggered_by_life(&rules[previous]) {
                break;
            }
            rules.swap(previous, current);
            current = previous;
        }
    }
}

fn life_at_or_below(vitals: LiveVitals, threshold: u8) -> bool {
    let max = vitals.health.usable_max();
    let current = vitals.health.current;
    (1..=99).contains(&threshold)
        && current > 0
        && max > 0
        && current <= max
        && i64::from(current) * 100 <= i64::from(max) * i64::from(threshold)
}

fn life_at_or_above(vitals: LiveVitals, threshold: u8) -> bool {
    let max = vitals.health.usable_max();
    let current = vitals.health.current;
    (1..=100).contains(&threshold)
        && current > 0
        && max > 0
        && current <= max
        && i64::from(current) * 100 >= i64::from(max) * i64::from(threshold)
}

#[derive(Debug, Default)]
pub struct SkillAttemptGuard {
    next_cast_at: Option<Instant>,
    retry_after: Option<Instant>,
}

/// Guard skills share a cooldown. Recheck this after each successful send so
/// two candidates from one preflight cannot send both guard keys in one tick.
pub fn skill_attempt_ready(
    attempts: &BTreeMap<SkillId, SkillAttemptGuard>,
    skill: SkillId,
    now: Instant,
) -> bool {
    if skill.is_guard() {
        attempts
            .iter()
            .filter(|(id, _)| id.is_guard())
            .all(|(_, guard)| guard.ready(now))
    } else {
        attempts.get(&skill).is_none_or(|guard| guard.ready(now))
    }
}

impl SkillAttemptGuard {
    pub fn ready(&self, now: Instant) -> bool {
        self.next_cast_at.is_none_or(|at| now >= at) && self.retry_after.is_none_or(|at| now >= at)
    }
    pub fn mark(&mut self, skill: SkillId, sent_at: Instant) {
        let gap = if skill == SkillId::Convocation {
            CONVOCATION_RECAST_GAP
        } else {
            MIN_ATTEMPT_GAP
        };
        self.next_cast_at = Some(sent_at + gap);
        self.retry_after = None;
    }
    pub fn defer(&mut self, now: Instant) {
        self.retry_after = Some(now + MIN_ATTEMPT_GAP);
    }
}

#[cfg(test)]
mod tests;
