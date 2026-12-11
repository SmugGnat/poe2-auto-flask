//! Continuous-motion timing; each game owns animation interpretation.
use std::time::{Duration, Instant};

pub(crate) const SAMPLE_MAX_GAP: Duration = Duration::from_millis(350);

#[derive(Debug, Default)]
pub(crate) struct RunTracker {
    started_at: Option<Instant>,
    previous_sample_at: Option<Instant>,
}

impl RunTracker {
    pub(crate) fn reset(&mut self) {
        self.started_at = None;
        self.previous_sample_at = None;
    }

    pub(crate) fn running_for(&mut self, running: bool, now: Instant) -> Option<Duration> {
        if !running {
            self.reset();
            return None;
        }

        let gap_too_large = self.previous_sample_at.is_some_and(|previous| {
            now.checked_duration_since(previous)
                .is_none_or(|elapsed| elapsed > SAMPLE_MAX_GAP)
        });
        if self.started_at.is_none() || gap_too_large {
            self.started_at = Some(now);
        }
        self.previous_sample_at = Some(now);
        self.started_at.map(|start| now.duration_since(start))
    }
}
