//! Shared Life/Mana feedback after a flask input. Each game owns slot identity,
//! eligibility and the snapshots used to observe a response.
use std::time::{Duration, Instant};

use crate::config::{Config, FlaskConfig, TimeRange};
use crate::game_state::{LiveVitals, VitalPool};

pub const RECOVERY_SETTLING_GUARD: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy)]
pub(crate) struct RecoveryAttempt {
    sent_at: Instant,
    charges_before: i32,
    resource_before: i32,
    last_resource: i32,
}

impl RecoveryAttempt {
    pub(crate) fn new(sent_at: Instant, charges_before: i32, resource_before: i32) -> Self {
        Self {
            sent_at,
            charges_before,
            resource_before,
            last_resource: resource_before,
        }
    }

    pub(crate) fn minimum_elapsed(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.sent_at) >= RECOVERY_SETTLING_GUARD
    }

    // Spent charges count even when new damage offsets healing. A fresh loss
    // independently permits another decision after the minimum wait.
    pub(crate) fn settled(
        &mut self,
        now: Instant,
        charges_now: Option<i32>,
        resource_now: Option<i32>,
    ) -> bool {
        let response = charges_now.is_some_and(|charges| charges < self.charges_before)
            || resource_now.is_some_and(|value| value > self.resource_before);
        let fresh_loss = resource_now.is_some_and(|value| value < self.last_resource);
        let settled = self.minimum_elapsed(now) && (response || fresh_loss);
        if let Some(value) = resource_now {
            self.last_resource = value;
        }
        settled
    }
}

/// Preset eligibility only. Both adapters still apply their own flask, input
/// and effect checks. Custom rules observe successful sends but use their own
/// conditions and minimum intervals.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RecoveryDecision {
    pub life: bool,
    pub mana: bool,
    pub critical: bool,
    pub emergency_percent: f32,
    pub reacting: bool,
}

impl RecoveryDecision {
    #[cfg(test)]
    pub(crate) fn untimed(config: &Config, vitals: LiveVitals) -> Self {
        RecoveryTimers::default().update(config, vitals, Instant::now())
    }
}

#[derive(Default)]
pub(crate) struct RecoveryTimers {
    life: ResourceTimer,
    mana: ResourceTimer,
}

#[derive(Default)]
struct ResourceTimer {
    options: FlaskConfig,
    sampled: Option<f32>,
    react_at: Option<Instant>,
    repeat_at: Option<Instant>,
    used_critical: bool,
}

fn sample_time(range: TimeRange) -> Duration {
    Duration::from_millis(fastrand::u64(
        u64::from(range.min_ms)..=u64::from(range.max_ms),
    ))
}

impl ResourceTimer {
    fn sample_threshold(&mut self) {
        let range = self.options.random_threshold;
        self.sampled = (self.options.enabled && range.enabled).then(|| {
            if range.min == range.max {
                range.min
            } else if range.min.fract() == 0.0 && range.max.fract() == 0.0 {
                fastrand::u32(range.min as u32..=range.max as u32) as f32
            } else {
                let value = range.min + fastrand::f32() * (range.max - range.min);
                ((value * 100.0).round() / 100.0).clamp(range.min, range.max)
            }
        });
    }

    fn configure(&mut self, options: FlaskConfig) {
        if self.options != options {
            *self = Self {
                options,
                ..Self::default()
            };
            self.sample_threshold();
        }
    }

    fn threshold(&self) -> f32 {
        self.sampled.unwrap_or(self.options.threshold_percent)
    }

    fn eligible(&mut self, percent: Option<f32>, critical: bool, now: Instant) -> bool {
        let Some(percent) = percent.filter(|_| self.options.enabled) else {
            self.react_at = None;
            return false;
        };
        let interval_ready = self.repeat_at.is_none_or(|deadline| now >= deadline);
        if critical {
            self.react_at = None;
            return interval_ready || !self.used_critical;
        }
        // Only a valid above-critical reading rearms the early use.
        self.used_critical = false;
        if percent > self.threshold() {
            self.react_at = None;
            return false;
        }
        if self.options.reaction_delay.enabled {
            let delay = self.options.reaction_delay;
            let deadline = self
                .react_at
                .get_or_insert_with(|| now + sample_time(delay));
            if now < *deadline {
                return false;
            }
        }
        interval_ready
    }

    fn sent(&mut self, sent_at: Instant, critical: bool) {
        self.react_at = None;
        self.used_critical = critical;
        self.repeat_at = (self.options.enabled && self.options.repeat_interval.enabled)
            .then(|| sent_at + sample_time(self.options.repeat_interval));
        self.sample_threshold();
    }
}

fn life_percent(vitals: LiveVitals) -> Option<f32> {
    let life = vitals.health;
    if life.current <= 0 || (life.total == 1 && vitals.energy_shield.is_some_and(|es| es.total > 0))
    {
        return None;
    }
    life.percentage()
}

impl RecoveryTimers {
    pub(crate) fn update(
        &mut self,
        config: &Config,
        vitals: LiveVitals,
        now: Instant,
    ) -> RecoveryDecision {
        self.life.configure(config.health);
        self.mana.configure(config.mana);
        let life = life_percent(vitals);
        let mana = vitals
            .mana
            .filter(|_| vitals.health.current > 0)
            .and_then(VitalPool::percentage);
        let critical = self.critical_at(life);
        let emergency_percent = if config.health.critical_enabled {
            config.health.critical_percent
        } else {
            (self.life.threshold() / 2.0).min(25.0)
        };
        RecoveryDecision {
            life: self.life.eligible(life, critical, now),
            mana: self.mana.eligible(mana, false, now),
            critical,
            emergency_percent,
            reacting: self.life.react_at.is_some() || self.mana.react_at.is_some(),
        }
    }

    pub(crate) fn critical_at(&self, life: Option<f32>) -> bool {
        let options = self.life.options;
        options.enabled
            && options.critical_enabled
            && life.is_some_and(|p| p <= options.critical_percent)
    }

    pub(crate) fn is_critical(&self, vitals: LiveVitals) -> bool {
        self.critical_at(life_percent(vitals))
    }

    pub(crate) fn sent(&mut self, life: bool, sent_at: Instant, critical: bool) {
        if life {
            self.life.sent(sent_at, critical);
        } else {
            self.mana.sent(sent_at, false);
        }
    }

    pub(crate) fn thresholds(&self) -> [Option<f32>; 2] {
        [self.life.sampled, self.mana.sampled]
    }

    pub(crate) fn cancel_reactions(&mut self) {
        self.life.react_at = None;
        self.mana.react_at = None;
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests;
