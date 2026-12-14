//! The UI owns the lifetime of a single Rust automation thread.
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::io;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use poe2_auto_flask::poe1::skills::SkillId;
use poe2_auto_flask::runtime::{
    BackendCommand, BackendControl, BackendStatus, Connection, FailureTracker, ObservedBuffs,
    ReadFailure,
};
use poe2_auto_flask::telemetry::{Pool, Reader, Snapshot};
use poe2_auto_flask::{backend, game::Game};
use slint::ComponentHandle;

use crate::{AppWindow, DetectedSkills, Editor};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct SkillRequest {
    active: bool,
    revision: u64,
}

#[derive(Clone, Default)]
struct DisplayState {
    backend: Option<BackendStatus>,
    telemetry: Option<Snapshot>,
    read_failure: Option<ReadFailure>,
    presentation_epoch: u64,
    presentation_buffs: ObservedBuffs,
    skill_request: SkillRequest,
}

impl DisplayState {
    fn finish_read(
        &mut self,
        tracker: &mut FailureTracker,
        reading: io::Result<Snapshot>,
        current: bool,
        now: Instant,
    ) -> bool {
        let (sample, failure) = if current {
            if self.telemetry.is_none() && self.read_failure.is_none() {
                tracker.clear();
            }
            match reading {
                Ok(sample) => {
                    tracker.clear();
                    (Some(sample), None)
                }
                Err(error) => (
                    None,
                    Some(tracker.record("Live display", &error.to_string(), now)),
                ),
            }
        } else {
            tracker.clear();
            (None, None)
        };
        let changed = self.telemetry != sample || self.read_failure != failure;
        self.telemetry = sample;
        self.read_failure = failure;
        changed
    }
}

fn detected_skills(present: Option<&BTreeSet<SkillId>>) -> DetectedSkills {
    let Some(present) = present else {
        return DetectedSkills::default();
    };
    DetectedSkills {
        known: true,
        bladefall: present.contains(&SkillId::BladefallOfTrarthus),
        blood_rage: present.contains(&SkillId::BloodRage),
        bone_offering: present.contains(&SkillId::BoneOffering),
        convocation: present.contains(&SkillId::Convocation),
        focus: present.contains(&SkillId::Focus),
        immortal_call: present.contains(&SkillId::ImmortalCall),
        molten_shell: present.contains(&SkillId::MoltenShell),
        spirit_offering: present.contains(&SkillId::SpiritOffering),
        steelskin: present.contains(&SkillId::Steelskin),
    }
}

fn pool_text(pool: Option<Pool>) -> slint::SharedString {
    pool.map(|pool| {
        format!(
            "{}/{}",
            grouped_number(pool.current),
            grouped_number(pool.maximum)
        )
        .into()
    })
    .unwrap_or_else(|| "—".into())
}

fn grouped_number(value: i32) -> String {
    let digits = value.unsigned_abs().to_string();
    let mut text = String::with_capacity(digits.len() + 4);
    if value < 0 {
        text.push('-');
    }
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

pub struct BackendHost {
    commands: SyncSender<BackendCommand>,
    completion: mpsc::Receiver<()>,
    worker: Option<JoinHandle<()>>,
    bridge: Option<JoinHandle<()>>,
}

impl BackendHost {
    pub fn start(
        options: backend::Options,
        window: &AppWindow,
        editor: &Rc<RefCell<Editor>>,
        window_open: Arc<AtomicBool>,
    ) -> io::Result<Self> {
        let (control, events, commands) = BackendControl::supervised();
        let (done_tx, done_rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("automation".into())
            .spawn(move || {
                let _ = backend::run(options, control);
                let _ = done_tx.send(());
            })?;
        let weak_ui = window.as_weak();
        let latest = Arc::new(Mutex::new(DisplayState::default()));
        let visible = Arc::new(AtomicBool::new(true));
        let visibility = visible.clone();
        let wake = commands.clone();
        let visibility_state = latest.clone();
        window.on_presentation_changed(move |active| {
            visibility.store(active, Ordering::Release);
            // Never show a pre-minimize sample as if it were live.
            {
                let mut state = visibility_state.lock().unwrap();
                state.presentation_epoch = state.presentation_epoch.wrapping_add(1);
                if !active {
                    state.telemetry = None;
                    state.read_failure = None;
                }
            }
            let _ = wake.try_send(BackendCommand::RequestStatus);
        });
        let skill_state = latest.clone();
        let skill_wake = commands.clone();
        let skill_ui = window.as_weak();
        window.on_skill_detection_changed(move |active| {
            {
                let mut state = skill_state.lock().unwrap();
                state.skill_request.active = active;
                state.skill_request.revision = state.skill_request.revision.wrapping_add(1);
                if let Some(sample) = &mut state.telemetry {
                    sample.present_skills = None;
                }
            }
            if active {
                if let Some(ui) = skill_ui.upgrade() {
                    ui.set_detected_skills(DetectedSkills::default());
                }
                let _ = skill_wake.try_send(BackendCommand::RequestStatus);
            }
        });
        let state = latest.clone();
        let ui_editor = editor.clone();
        let ui_weak = window.as_weak();
        window.on_refresh_backend(move || {
            if let Some(ui) = ui_weak.upgrade() {
                if !ui.get_presentation_active() {
                    return;
                }
                let state = state.lock().unwrap().clone();
                let mut editor = ui_editor.borrow_mut();
                let game_focused = state.backend.as_ref().is_some_and(|s| s.focused)
                    && !editor.backend_status.as_ref().is_some_and(|s| s.focused);
                let target = |status: Option<&BackendStatus>| {
                    status.and_then(|s| Some((s.game?, s.process_id?)))
                };
                if target(state.backend.as_ref()) != target(editor.backend_status.as_ref()) {
                    editor.rule_preview.invalidate();
                    ui.set_rule_feedback("".into());
                }
                editor.backend_status = state.backend.map(|mut status| {
                    status.seen_buffs.merge(&state.presentation_buffs);
                    status
                });
                editor.presentation_failure = state.read_failure;
                editor.update_backend_state(&ui);
                crate::rules_ui::sync_input_preview(&editor, &ui);
                drop(editor);
                let sample = state.telemetry.as_ref();
                ui.set_detected_skills(detected_skills(
                    sample.and_then(|s| s.present_skills.as_ref()),
                ));
                ui.set_live_life(pool_text(sample.map(|s| s.life)));
                ui.set_live_mana(pool_text(sample.and_then(|s| s.mana)));
                ui.set_live_shield(pool_text(sample.and_then(|s| s.shield)));
                ui.set_live_character_name(
                    sample
                        .and_then(|s| s.character_name.as_deref())
                        .unwrap_or("")
                        .into(),
                );
                ui.set_live_area(
                    sample
                        .map(|s| s.area.as_str())
                        .unwrap_or("Waiting for game state")
                        .into(),
                );
                ui.set_live_area_detail(slint::StyledText::from_plain_text(&ui.get_live_area()));
                if game_focused {
                    ui.invoke_game_window_focused();
                }
            }
        });
        let select = commands.clone();
        window.on_choose_running_game(move |index| {
            let game = if index == 0 {
                poe2_auto_flask::game::Game::Poe1
            } else {
                poe2_auto_flask::game::Game::Poe2
            };
            let _ = select.try_send(BackendCommand::SelectGame(game));
        });
        let under_wine = poe2_auto_flask::platform::running_under_wine();
        let update_pending = Arc::new(AtomicBool::new(false));
        let bridge = match thread::Builder::new()
            .name("backend-status".into())
            .spawn(move || {
                let mut status: Option<BackendStatus> = None;
                let mut reader = None;
                let mut target = None;
                let mut next_sample = Instant::now();
                let mut last_skill_request = SkillRequest::default();
                let mut read_failures = FailureTracker::default();
                let capture_covered = |status: Option<&BackendStatus>| {
                    window_open.load(Ordering::Acquire)
                        && status.is_some_and(|status| {
                            status.connection == Connection::Connected
                                && status.game == Some(Game::Poe2)
                                && status.focused
                                && !status.enabled
                        })
                };
                loop {
                    let active = visible.load(Ordering::Acquire);
                    let sample_due =
                        (active || capture_covered(status.as_ref())) && target.is_some();
                    let warning_due = active
                        && latest
                            .lock()
                            .unwrap()
                            .read_failure
                            .as_ref()
                            .is_some_and(|failure| !failure.persistent);
                    let next_wake = if warning_due {
                        read_failures
                            .deadline()
                            .map_or(next_sample, |at| at.min(next_sample))
                    } else {
                        next_sample
                    };
                    let event = if sample_due {
                        events.recv_timeout(next_wake.saturating_duration_since(Instant::now()))
                    } else {
                        events
                            .recv()
                            .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
                    };
                    let mut changed = false;
                    match event {
                        Ok(state) => {
                            let next_target = if state.connection == Connection::Connected {
                                state.game.zip(state.process_id)
                            } else {
                                None
                            };
                            let mut display = latest.lock().unwrap();
                            changed = display.backend.as_ref() != Some(&state);
                            display.backend = Some(state.clone());
                            if next_target != target {
                                target = next_target;
                                reader = None;
                                display.telemetry = None;
                                display.read_failure = None;
                                read_failures.clear();
                                display.presentation_buffs = ObservedBuffs::default();
                                next_sample = Instant::now();
                            }
                            status = Some(state);
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                    // This bridge owns its own read-only session. The automation
                    // thread never waits for a presentation read or render.
                    let skill_request = latest.lock().unwrap().skill_request;
                    if skill_request != last_skill_request {
                        last_skill_request = skill_request;
                        if skill_request.active {
                            next_sample = Instant::now();
                        }
                    }
                    if visible.load(Ordering::Acquire) && Instant::now() >= next_sample {
                        if let Some((game, pid)) = target {
                            let epoch = latest.lock().unwrap().presentation_epoch;
                            let mut reading = (|| {
                                if reader.is_none() {
                                    reader = Some(Reader::open(game, pid)?);
                                }
                                reader
                                    .as_mut()
                                    .expect("opened reader")
                                    .sample(skill_request.active)
                            })();
                            let retry = if reading.is_ok() {
                                500
                            } else if reader.is_some() {
                                1500
                            } else {
                                5000
                            };
                            let observed = if game == poe2_auto_flask::game::Game::Poe2
                                && reading.is_ok()
                                && !status.as_ref().is_some_and(|s| s.enabled && s.focused)
                            {
                                reader.as_mut().and_then(|r| r.poe2_buff_catalog().ok())
                            } else {
                                None
                            };
                            next_sample = Instant::now() + Duration::from_millis(retry);
                            let mut display = latest.lock().unwrap();
                            // A scan started before leaving or reopening Skills
                            // cannot supply the result for the new view.
                            if skill_request != display.skill_request {
                                if let Ok(sample) = &mut reading {
                                    sample.present_skills = None;
                                }
                            }
                            let current = visible.load(Ordering::Acquire)
                                && epoch == display.presentation_epoch;
                            changed |= display.finish_read(
                                &mut read_failures,
                                reading,
                                current,
                                Instant::now(),
                            );
                            if visible.load(Ordering::Acquire) {
                                if let Some(observed) = observed {
                                    changed |= display.presentation_buffs.merge(&observed);
                                }
                            }
                        }
                    } else if capture_covered(status.as_ref()) && Instant::now() >= next_sample {
                        // Keep collecting just the PoE2 buff catalog while the game
                        // covers the open app and automation is off. No UI refresh.
                        if let Some((game, pid)) = target {
                            if reader.is_none() {
                                reader = Reader::open(game, pid).ok();
                            }
                            let observed = reader.as_mut().and_then(|r| r.poe2_buff_catalog().ok());
                            let interval = if observed.is_some() { 500 } else { 1500 };
                            next_sample = Instant::now() + Duration::from_millis(interval);
                            if let Some(observed) =
                                observed.filter(|_| capture_covered(status.as_ref()))
                            {
                                latest.lock().unwrap().presentation_buffs.merge(&observed);
                            }
                        }
                    }
                    if visible.load(Ordering::Acquire) && read_failures.persistent(Instant::now()) {
                        if let Some(failure) = latest.lock().unwrap().read_failure.as_mut() {
                            if !failure.persistent {
                                failure.persistent = true;
                                changed = true;
                            }
                        }
                    }
                    let finished = under_wine
                        && status
                            .as_ref()
                            .is_some_and(|s| s.connection == Connection::Exited);
                    if !(finished || changed && visible.load(Ordering::Acquire)) {
                        continue;
                    }
                    if update_pending.swap(true, Ordering::AcqRel) {
                        continue;
                    }
                    let weak_ui = weak_ui.clone();
                    let ui_latest = latest.clone();
                    let ui_pending = update_pending.clone();
                    if slint::invoke_from_event_loop(move || {
                        ui_pending.store(false, Ordering::Release);
                        if let Some(ui) = weak_ui.upgrade() {
                            if ui.get_presentation_active() {
                                ui.invoke_refresh_backend();
                            }
                            let finished =
                                ui_latest
                                    .lock()
                                    .unwrap()
                                    .backend
                                    .as_ref()
                                    .is_some_and(|state| {
                                        state.connection
                                            == poe2_auto_flask::runtime::Connection::Exited
                                    });
                            if finished && under_wine {
                                let _ = slint::quit_event_loop();
                            }
                        }
                    })
                    .is_err()
                    {
                        break;
                    }
                }
            }) {
            Ok(bridge) => bridge,
            Err(error) => {
                let _ = commands.send(BackendCommand::Shutdown);
                let _ = worker.join();
                return Err(error);
            }
        };
        Ok(Self {
            commands,
            completion: done_rx,
            worker: Some(worker),
            bridge: Some(bridge),
        })
    }

    pub fn shutdown(&mut self) {
        let Some(worker) = self.worker.take() else {
            return;
        };
        // Restore requests may briefly fill the queue. Explicit Quit must
        // still deliver shutdown before waiting for the worker.
        let _ = self.commands.send(BackendCommand::Shutdown);
        if self.completion.recv_timeout(Duration::from_secs(2)).is_ok() {
            let _ = worker.join();
            if let Some(bridge) = self.bridge.take() {
                let _ = bridge.join();
            }
        }
    }
}

impl Drop for BackendHost {
    fn drop(&mut self) {
        if self.worker.is_some() {
            self.shutdown();
        }
    }
}

#[cfg(test)]
mod tests;
