//! PoE1 input settling: 350ms per utility slot; recovery uses state feedback.
//! Life/Mana share a one-tick guard across all duplicate slots. Once the game
//! reports spent charges, a resource increase, or a fresh resource loss, the
//! ordinary vitals/effects decision is allowed to run again without a fixed
//! 900ms cooldown. No additional process memory reads are performed here.
use std::time::{Duration, Instant};

use crate::game_state::LiveVitals;
use crate::recovery::RecoveryAttempt;

use super::buffs::EffectsSnapshot;
use super::flasks::{FlaskSnapshot, FLASK_SLOT_COUNT};
use super::types::{FlaskType, UniqueFlask};

pub const SETTLING_GUARD: Duration = Duration::from_millis(350);
pub use crate::recovery::RECOVERY_SETTLING_GUARD;

#[derive(Debug, Clone, Copy)]
struct PendingRecovery {
    slot: usize,
    attempt: RecoveryAttempt,
}

#[derive(Debug, Default)]
pub struct ActivationGuard {
    last_sent: [Option<(FlaskType, Instant)>; FLASK_SLOT_COUNT],
    life: Option<PendingRecovery>,
    mana: Option<PendingRecovery>,
    unique_pending: [Option<i32>; FLASK_SLOT_COUNT],
}

impl ActivationGuard {
    pub fn reset(&mut self) {
        self.last_sent.fill(None);
        self.life = None;
        self.mana = None;
        self.unique_pending.fill(None);
    }
    /// Queried after apply_to() has consumed any acknowledged recovery.
    /// An unacknowledged input cannot use the active-Life emergency bypass.
    pub fn life_input_pending(&self) -> bool {
        self.life.is_some()
    }

    pub(crate) fn slot_recently_sent(&self, slot: usize, now: Instant) -> bool {
        self.last_sent[slot]
            .is_some_and(|(_, sent_at)| now.saturating_duration_since(sent_at) < SETTLING_GUARD)
    }

    /// Record exactly the sampled, pre-send charges and most recently verified
    /// vitals. Only called after SendInput succeeded.
    pub fn mark(
        &mut self,
        slot: usize,
        kind: FlaskType,
        now: Instant,
        vitals: LiveVitals,
        flasks: &FlaskSnapshot,
    ) {
        let Some(entry) = self.last_sent.get_mut(slot) else {
            return;
        };
        *entry = Some((kind, now));
        if matches!(kind, FlaskType::Life | FlaskType::Mana) {
            let charges_before = flasks.slots[slot]
                .as_ref()
                .filter(|flask| flask.flask_type == kind)
                .map(|flask| flask.current_charges);
            if let (Some(charges_before), Some(resource_before)) =
                (charges_before, resource_current(vitals, kind))
            {
                let attempt = PendingRecovery {
                    slot,
                    attempt: RecoveryAttempt::new(now, charges_before, resource_before),
                };
                match kind {
                    FlaskType::Life => self.life = Some(attempt),
                    FlaskType::Mana => self.mana = Some(attempt),
                    _ => (),
                }
            }
        }
    }

    /// A unique charges-ready rule must not repeat a failed or unacknowledged
    /// activation. Retry only after we observe the spent charges.
    pub fn mark_unique(&mut self, slot: usize, flasks: &FlaskSnapshot) {
        if let Some(entry) = self.unique_pending.get_mut(slot) {
            *entry = flasks.slots[slot]
                .as_ref()
                .filter(|flask| flask.unique == Some(UniqueFlask::WrithingJar))
                .map(|flask| flask.current_charges);
        }
    }

    /// Adds temporary virtual effects only to the current decision snapshot.
    /// Active in-game effects are never removed or overwritten.
    pub fn apply_to(
        &mut self,
        now: Instant,
        vitals: LiveVitals,
        flasks: &FlaskSnapshot,
        effects: &mut EffectsSnapshot,
    ) {
        // Utility key settling stays per-slot and must never delay Life/Mana.
        for (slot, last) in self.last_sent.iter().enumerate() {
            if let Some((kind, sent_at)) = last {
                if !matches!(kind, FlaskType::Life | FlaskType::Mana)
                    && now.saturating_duration_since(*sent_at) < SETTLING_GUARD
                    && flasks.slots[slot]
                        .as_ref()
                        .is_some_and(|flask| flask.flask_type == *kind)
                {
                    effects.slots_active[slot] = true;
                }
            }
        }

        for (slot, pending) in self.unique_pending.iter_mut().enumerate() {
            let Some(charges_before) = *pending else {
                continue;
            };
            match flasks.slots[slot].as_ref() {
                Some(flask) if flask.unique == Some(UniqueFlask::WrithingJar) => {
                    if flask.current_charges < charges_before {
                        *pending = None;
                    } else {
                        effects.slots_active[slot] = true;
                    }
                }
                _ => *pending = None, // The equipped unique was removed.
            }
        }

        Self::apply_recovery(
            &mut self.life,
            FlaskType::Life,
            now,
            vitals,
            flasks,
            effects,
        );
        Self::apply_recovery(
            &mut self.mana,
            FlaskType::Mana,
            now,
            vitals,
            flasks,
            effects,
        );
    }

    fn apply_recovery(
        pending: &mut Option<PendingRecovery>,
        kind: FlaskType,
        now: Instant,
        vitals: LiveVitals,
        flasks: &FlaskSnapshot,
        effects: &mut EffectsSnapshot,
    ) {
        let Some(previous) = pending.as_mut() else {
            return;
        };
        let resource_now = resource_current(vitals, kind);
        let charges_now = flasks.slots[previous.slot]
            .as_ref()
            .filter(|flask| flask.flask_type == kind)
            .map(|flask| flask.current_charges);

        if previous.attempt.settled(now, charges_now, resource_now) {
            *pending = None;
            return;
        }

        // Any same-type slot blocks the entire type, including other equipped
        // instant flasks. It never blocks the opposite recovery resource.
        if let Some(slot) = flasks
            .slots
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|flask| flask.flask_type == kind))
        {
            effects.slots_active[slot] = true;
        }
    }
}

fn resource_current(vitals: LiveVitals, kind: FlaskType) -> Option<i32> {
    match kind {
        FlaskType::Life => Some(vitals.health.current),
        FlaskType::Mana => vitals.mana.map(|mana| mana.current),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
