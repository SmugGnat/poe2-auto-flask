//! Owned status values and bounded, nonblocking communication with the UI.
use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::sync::Arc;
use std::time::Duration;

use crate::config::{Config, ConfigManager};
use crate::game::Game;

mod failure;
pub use failure::{FailureTracker, ReadFailure, READ_FAILURE_DELAY};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Connection {
    #[default]
    Starting,
    Waiting,
    ChoosingGame,
    Validating,
    Connected,
    Exited,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AppliedSettings {
    pub profile_id: Option<String>,
    pub config: Config,
    pub automation_key: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BackendStatus {
    pub connection: Connection,
    pub game: Option<Game>,
    pub process_id: Option<u32>,
    pub enabled: bool,
    pub focused: bool,
    pub reason: String,
    pub config_error: Option<String>,
    pub read_failure: Option<ReadFailure>,
    pub applied: Option<AppliedSettings>,
    pub seen_buffs: ObservedBuffs,
    pub recovery_thresholds: [Option<f32>; 2],
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ObservedBuffs(Arc<BTreeMap<String, bool>>);

impl ObservedBuffs {
    pub fn include(&mut self, name: &str, stackable: bool) -> bool {
        const LIMIT: usize = 1024;
        match self.0.get(name) {
            Some(&previous) if previous || !stackable => return false,
            None if self.0.len() >= LIMIT => return false,
            _ => {}
        }
        Arc::make_mut(&mut self.0).insert(name.to_owned(), stackable);
        true
    }

    pub fn merge(&mut self, other: &Self) -> bool {
        let mut changed = false;
        for (name, &stackable) in other.0.iter() {
            changed |= self.include(name, stackable);
        }
        changed
    }

    pub fn names(&self, stackable_only: bool) -> impl Iterator<Item = &str> {
        self.0
            .iter()
            .filter(move |(_, stackable)| !stackable_only || **stackable)
            .map(|(name, _)| name.as_str())
    }
}

pub enum BackendCommand {
    Shutdown,
    SelectGame(Game),
    RequestStatus,
}

pub struct BackendControl {
    status: BackendStatus,
    events: Option<SyncSender<BackendStatus>>,
    commands: Option<Receiver<BackendCommand>>,
    pending: bool,
    stopping: bool,
    failure_tracker: FailureTracker,
    selected_game: Option<Game>,
}

impl BackendControl {
    pub fn standalone() -> Self {
        Self {
            status: BackendStatus::default(),
            events: None,
            commands: None,
            pending: false,
            stopping: false,
            failure_tracker: FailureTracker::default(),
            selected_game: None,
        }
    }

    pub fn supervised() -> (Self, Receiver<BackendStatus>, SyncSender<BackendCommand>) {
        let (events_tx, events_rx) = mpsc::sync_channel(8);
        let (commands_tx, commands_rx) = mpsc::sync_channel(8);
        let control = Self {
            events: Some(events_tx),
            commands: Some(commands_rx),
            ..Self::standalone()
        };
        (control, events_rx, commands_tx)
    }

    pub fn is_supervised(&self) -> bool {
        self.events.is_some()
    }

    fn update(&mut self, change: impl FnOnce(&mut BackendStatus)) {
        let previous = self.status.clone();
        change(&mut self.status);
        self.pending |= previous != self.status;
        self.publish();
    }

    fn publish(&mut self) {
        if !self.pending {
            return;
        }
        if let Some(sender) = &self.events {
            match sender.try_send(self.status.clone()) {
                Ok(()) => self.pending = false,
                Err(TrySendError::Full(_)) => {}
                Err(TrySendError::Disconnected(_)) => self.stopping = true,
            }
        } else {
            self.pending = false;
        }
    }

    pub fn connection(
        &mut self,
        connection: Connection,
        game: Option<Game>,
        reason: impl Into<String>,
    ) {
        let reason = reason.into();
        if self.status.connection != connection || self.status.game != game {
            self.clear_read_failure();
        }
        self.update(|state| {
            state.connection = connection;
            state.game = game;
            state.reason = reason;
            if connection != Connection::Connected {
                state.recovery_thresholds = [None; 2];
                state.enabled = false;
                state.focused = false;
            }
            if matches!(
                connection,
                Connection::Waiting | Connection::Exited | Connection::Failed
            ) {
                state.process_id = None;
                if !state.seen_buffs.0.is_empty() {
                    state.seen_buffs = ObservedBuffs::default();
                }
            }
        });
    }

    pub fn attached(&mut self, pid: u32) {
        if self.status.process_id != Some(pid) {
            self.clear_read_failure();
        }
        self.update(|state| {
            if state.process_id != Some(pid) {
                state.recovery_thresholds = [None; 2];
                state.seen_buffs = ObservedBuffs::default();
            }
            state.process_id = Some(pid);
        });
    }

    #[cfg(any(windows, test))]
    pub(crate) fn observe_buffs<'a>(&mut self, effects: impl Iterator<Item = (&'a str, bool)>) {
        if self.is_supervised() {
            for (name, stackable) in effects {
                self.pending |= self.status.seen_buffs.include(name, stackable);
            }
            self.publish();
        }
    }

    #[cfg(any(windows, test))]
    pub(crate) fn recovery_thresholds(&mut self, values: [Option<f32>; 2]) {
        if self.is_supervised() && self.status.recovery_thresholds != values {
            self.update(|state| state.recovery_thresholds = values);
        }
    }

    pub fn automation(&mut self, enabled: bool, focused: bool, reason: &str) {
        if (
            self.status.enabled,
            self.status.focused,
            self.status.reason.as_str(),
        ) == (enabled, focused, reason)
        {
            return;
        }
        self.update(|state| {
            if !enabled {
                state.recovery_thresholds = [None; 2];
            }
            state.enabled = enabled;
            state.focused = focused;
            state.reason = reason.to_owned();
        });
    }

    #[cfg(any(windows, test))]
    pub(crate) fn report_read_failure(
        &mut self,
        stage: &str,
        reason: &str,
        now: std::time::Instant,
    ) {
        let report = self.failure_tracker.record(stage, reason, now);
        if self.status.read_failure.as_ref() != Some(&report) {
            self.update(|state| state.read_failure = Some(report));
        }
    }

    #[cfg(any(windows, test))]
    pub(crate) fn advance_read_failure(&mut self, now: std::time::Instant) {
        if self
            .status
            .read_failure
            .as_ref()
            .is_some_and(|failure| !failure.persistent)
            && self.failure_tracker.persistent(now)
        {
            self.update(|state| {
                if let Some(failure) = &mut state.read_failure {
                    failure.persistent = true;
                }
            });
        }
    }

    pub(crate) fn clear_read_failure(&mut self) {
        self.failure_tracker.clear();
        if self.status.read_failure.is_some() {
            self.update(|state| state.read_failure = None);
        }
    }

    pub fn applied(&mut self, manager: &ConfigManager) {
        self.update(|state| {
            state.recovery_thresholds = [None; 2];
            state.applied = Some(AppliedSettings {
                profile_id: manager.active_profile_id().map(str::to_owned),
                config: manager.current().clone(),
                automation_key: manager.automation_key().label(),
            });
            state.config_error = None;
        });
    }

    pub fn config_error(&mut self, error: String) {
        self.update(|state| state.config_error = Some(error));
    }

    fn command(&mut self, command: BackendCommand) {
        match command {
            BackendCommand::Shutdown => self.stopping = true,
            BackendCommand::SelectGame(game) => self.selected_game = Some(game),
            BackendCommand::RequestStatus => self.pending = true,
        }
    }

    pub fn is_stopping(&mut self) -> bool {
        self.publish();
        loop {
            let command = self.commands.as_ref().map(Receiver::try_recv);
            match command {
                Some(Ok(command)) => self.command(command),
                Some(Err(TryRecvError::Disconnected)) => {
                    self.stopping = true;
                    break;
                }
                _ => break,
            }
        }
        self.stopping
    }

    pub fn wait(&mut self, duration: Duration) {
        if let Some(receiver) = &self.commands {
            match receiver.recv_timeout(duration) {
                Ok(command) => self.command(command),
                Err(mpsc::RecvTimeoutError::Disconnected) => self.stopping = true,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        } else {
            std::thread::sleep(duration);
        }
    }

    pub fn take_selected_game(&mut self) -> Option<Game> {
        self.selected_game.take()
    }

    /// Called after the engine has stopped. Deliver the final state even when
    /// the bounded channel was full during an automation tick.
    pub fn finish(&mut self, result: &std::io::Result<()>) {
        self.status.recovery_thresholds = [None; 2];
        self.status.enabled = false;
        self.status.focused = false;
        self.status.process_id = None;
        if let Err(error) = result {
            self.status.connection = Connection::Failed;
            self.status.reason = error.to_string();
        } else {
            self.status.connection = Connection::Exited;
            self.status.reason = "Game disconnected".to_owned();
        }
        if let Some(sender) = &self.events {
            let _ = sender.send(self.status.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_updates_are_coalesced_and_disarming_clears_samples() {
        let (mut control, events, _commands) = BackendControl::supervised();
        control.automation(true, true, "ENABLED");
        control.recovery_thresholds([Some(52.0), None]);
        assert_eq!(
            events.try_iter().last().unwrap().recovery_thresholds,
            [Some(52.0), None]
        );
        control.recovery_thresholds([Some(52.0), None]);
        assert!(events.try_recv().is_err());
        control.automation(false, false, "DISABLED");
        assert_eq!(events.try_recv().unwrap().recovery_thresholds, [None; 2]);
    }

    #[test]
    fn observed_buff_catalog_retains_names_until_the_client_changes() {
        let (mut control, events, _commands) = BackendControl::supervised();
        control.attached(1);
        control.observe_buffs([("onslaught", false), ("fortification", true)].into_iter());
        let snapshot = events.try_iter().last().unwrap();
        assert_eq!(
            snapshot.seen_buffs.names(true).collect::<Vec<_>>(),
            ["fortification"]
        );
        control.observe_buffs(std::iter::empty());
        assert!(events.try_iter().next().is_none());
        control.attached(2);
        assert!(events
            .try_iter()
            .last()
            .unwrap()
            .seen_buffs
            .names(false)
            .next()
            .is_none());
    }

    #[test]
    fn full_status_channel_keeps_latest_state_and_shutdown_remains_available() {
        let (mut control, events, commands) = BackendControl::supervised();
        for i in 0..20 {
            control.connection(
                Connection::Waiting,
                Some(Game::Poe1),
                format!("Waiting {i}"),
            );
        }
        assert_eq!(events.try_iter().count(), 8);
        assert!(!control.is_stopping());
        assert_eq!(events.recv().unwrap().reason, "Waiting 19");
        commands.send(BackendCommand::Shutdown).unwrap();
        assert!(control.is_stopping());
    }

    #[test]
    fn losing_the_ui_stops_the_backend() {
        let (mut control, events, commands) = BackendControl::supervised();
        drop(events);
        drop(commands);
        assert!(control.is_stopping());
    }

    #[test]
    fn restored_ui_can_request_unchanged_status_and_disconnect_clears_pid() {
        let (mut control, events, commands) = BackendControl::supervised();
        control.attached(42);
        control.connection(Connection::Connected, Some(Game::Poe1), "DISABLED");
        let connected = events.try_iter().last().unwrap();
        assert_eq!(connected.process_id, Some(42));
        commands.send(BackendCommand::RequestStatus).unwrap();
        assert!(!control.is_stopping());
        assert!(!control.is_stopping());
        assert_eq!(events.recv().unwrap(), connected);
        control.connection(Connection::Waiting, Some(Game::Poe1), "Waiting");
        assert_eq!(events.recv().unwrap().process_id, None);
    }
    #[test]
    fn read_failure_details_coalesce_promote_and_clear_without_disarming() {
        use std::time::Instant;
        let (mut control, events, _commands) = BackendControl::supervised();
        control.connection(Connection::Connected, Some(Game::Poe2), "ENABLED");
        control.automation(true, true, "ENABLED");
        events.try_iter().for_each(drop);
        let now = Instant::now();
        control.report_read_failure("Game data", "Buff vector changed", now);
        let first = events.recv().unwrap();
        assert!(first.enabled);
        assert!(!first.read_failure.unwrap().persistent);
        control.report_read_failure("Game data", "Buff vector changed", now);
        assert!(
            events.try_recv().is_err(),
            "unchanged failures must not flood the channel"
        );
        control.automation(true, false, "PAUSED (not focused)");
        events.try_iter().for_each(drop);
        control.advance_read_failure(now + READ_FAILURE_DELAY);
        let paused = events.recv().unwrap();
        assert!(!paused.focused);
        assert!(paused.enabled);
        assert!(
            paused.read_failure.unwrap().persistent,
            "failure remains inspectable after focusing the UI"
        );
        control.report_read_failure("Reconnect", "Player unavailable", now + READ_FAILURE_DELAY);
        let retry = events.recv().unwrap().read_failure.unwrap();
        assert_eq!(retry.first_reason.as_deref(), Some("Buff vector changed"));
        control.clear_read_failure();
        assert!(events.recv().unwrap().read_failure.is_none());
        assert!(control.status.enabled);
        control.report_read_failure("Game data", "Skill unavailable", now + READ_FAILURE_DELAY);
        control.connection(Connection::Waiting, Some(Game::Poe1), "Waiting");
        assert!(
            control.status.read_failure.is_none(),
            "no stale issue after disconnect or switching games"
        );
        control.report_read_failure("Game data", "Old process failure", now);
        control.attached(123);
        assert!(
            control.status.read_failure.is_none(),
            "new processes never inherit old failures"
        );
    }
}
