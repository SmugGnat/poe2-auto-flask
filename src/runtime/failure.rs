//! Owned read-failure reports; the grace period affects presentation only.
use std::time::{Duration, Instant};

pub const READ_FAILURE_DELAY: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadFailure {
    pub stage: String,
    pub reason: String,
    pub first_reason: Option<String>,
    pub persistent: bool,
}

#[derive(Default)]
pub struct FailureTracker {
    since: Option<Instant>,
    first_reason: Option<String>,
}

impl FailureTracker {
    pub fn record(&mut self, stage: &str, reason: &str, now: Instant) -> ReadFailure {
        let since = *self.since.get_or_insert(now);
        let reason: String = reason.chars().take(2048).collect();
        let first = self.first_reason.get_or_insert_with(|| reason.clone());
        ReadFailure {
            stage: stage.chars().take(64).collect(),
            first_reason: (first != &reason).then(|| first.clone()),
            reason,
            persistent: now.saturating_duration_since(since) >= READ_FAILURE_DELAY,
        }
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.since.map(|since| since + READ_FAILURE_DELAY)
    }

    pub fn persistent(&self, now: Instant) -> bool {
        self.since
            .is_some_and(|since| now.saturating_duration_since(since) >= READ_FAILURE_DELAY)
    }

    pub fn clear(&mut self) {
        self.since = None;
        self.first_reason = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_are_immediate_warning_is_delayed_and_recovery_restarts_grace() {
        let now = Instant::now();
        let mut tracker = FailureTracker::default();
        let first = tracker.record("Game data", "Buff list changed", now);
        assert_eq!(first.reason, "Buff list changed");
        assert!(!first.persistent);
        assert!(
            !tracker
                .record(
                    "Game data",
                    "Buff list changed",
                    now + READ_FAILURE_DELAY - Duration::from_millis(1)
                )
                .persistent
        );
        assert!(
            tracker
                .record("Reconnect", "Area unavailable", now + READ_FAILURE_DELAY)
                .persistent
        );
        tracker.clear();
        assert!(
            !tracker
                .record(
                    "Game data",
                    "Skill state unavailable",
                    now + READ_FAILURE_DELAY
                )
                .persistent
        );
    }

    #[test]
    fn reports_are_bounded_without_splitting_unicode() {
        let mut tracker = FailureTracker::default();
        let report = tracker.record(&"x".repeat(200), &"あ".repeat(5000), Instant::now());
        assert_eq!(report.stage.len(), 64);
        assert_eq!(report.reason.chars().count(), 2048);
    }
}
