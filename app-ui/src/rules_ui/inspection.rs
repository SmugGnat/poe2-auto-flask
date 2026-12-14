//! One on-demand inspection worker with one replaceable pending request.
use std::{
    io,
    sync::{Arc, Condvar, Mutex},
};

use poe2_auto_flask::{
    game::Game,
    rule_runtime::{InspectionRequest, RuleInspection},
    rules::Branch,
    telemetry::Reader,
};

use super::{show_result, PreviewState};

pub(super) struct Job {
    pub game: Game,
    pub pid: u32,
    pub branch: Branch,
    pub request: InspectionRequest,
    pub revision: u64,
    pub input: Option<(
        poe2_auto_flask::input::monitor::InputFrame,
        std::time::Duration,
    )>,
    pub preview: Arc<PreviewState>,
    pub ui: slint::Weak<crate::AppWindow>,
}

pub(super) struct Worker {
    queue: Latest<Job>,
}

impl Worker {
    pub fn new() -> io::Result<Self> {
        Ok(Self {
            queue: Latest::spawn(|| {
                let mut reader: Option<(Game, u32, Reader)> = None;
                move |job: Job| {
                    if job.preview.stale(job.revision) {
                        return;
                    }
                    if reader
                        .as_ref()
                        .is_none_or(|(game, pid, _)| (*game, *pid) != (job.game, job.pid))
                    {
                        reader = None;
                        match Reader::open(job.game, job.pid) {
                            Ok(value) => reader = Some((job.game, job.pid, value)),
                            Err(error) => {
                                job.complete(Err(error));
                                return;
                            }
                        }
                    }
                    let result = reader
                        .as_mut()
                        .expect("reader initialized above")
                        .2
                        .inspect_rule_with_input(&job.branch, job.request, job.input.clone());
                    if result.is_err() {
                        reader = None;
                    }
                    job.complete(result);
                }
            })?,
        })
    }

    pub fn submit(&self, job: Job) {
        self.queue.submit(job);
    }
    pub fn clear(&self) {
        self.queue.clear();
    }
}

impl Job {
    fn complete(self, result: io::Result<RuleInspection>) {
        if self.preview.stale(self.revision) {
            return;
        }
        if let Ok(
            RuleInspection::Buffs(Some(names))
            | RuleInspection::Skills {
                observed: Some(names),
                ..
            },
        ) = &result
        {
            self.preview
                .remember(self.game, self.request, names.iter().map(String::as_str));
        }
        let _ = self.ui.upgrade_in_event_loop(move |ui| {
            if !self.preview.stale(self.revision)
                && ui.get_page() == 4
                && ui.get_presentation_active()
            {
                show_result(
                    &ui,
                    self.game,
                    self.request,
                    self.branch,
                    result,
                    &self.preview.remembered(self.game, self.request),
                );
            }
        });
    }
}

struct Pending<T> {
    job: Option<T>,
    stopped: bool,
}
struct Queue<T> {
    pending: Mutex<Pending<T>>,
    wake: Condvar,
}
struct Latest<T> {
    queue: Arc<Queue<T>>,
}

impl<T: Send + 'static> Latest<T> {
    fn spawn<R: FnMut(T) + 'static>(
        setup: impl FnOnce() -> R + Send + 'static,
    ) -> io::Result<Self> {
        let queue = Arc::new(Queue {
            pending: Mutex::new(Pending {
                job: None,
                stopped: false,
            }),
            wake: Condvar::new(),
        });
        let worker = Arc::clone(&queue);
        std::thread::Builder::new()
            .name("rule-inspection".into())
            .spawn(move || {
                let mut run = setup();
                loop {
                    let job = {
                        let Ok(mut pending) = worker.pending.lock() else {
                            return;
                        };
                        while !pending.stopped && pending.job.is_none() {
                            pending = match worker.wake.wait(pending) {
                                Ok(value) => value,
                                Err(_) => return,
                            };
                        }
                        if pending.stopped {
                            return;
                        }
                        pending.job.take()
                    };
                    if let Some(job) = job {
                        run(job);
                    }
                }
            })?;
        Ok(Self { queue })
    }

    fn submit(&self, job: T) {
        if let Ok(mut pending) = self.queue.pending.lock() {
            if !pending.stopped {
                pending.job = Some(job);
                self.queue.wake.notify_one();
            }
        }
    }

    fn clear(&self) {
        if let Ok(mut pending) = self.queue.pending.lock() {
            pending.job = None;
        }
    }
}

impl<T> Drop for Latest<T> {
    fn drop(&mut self) {
        if let Ok(mut pending) = self.queue.pending.lock() {
            pending.stopped = true;
            pending.job = None;
            self.queue.wake.notify_one();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::mpsc, time::Duration};

    use super::*;

    #[test]
    fn pending_work_is_bounded_and_latest_wins() {
        let (started_tx, started_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        let worker = Latest::spawn(move || {
            move |value| {
                started_tx.send(value).unwrap();
                resume_rx.recv().unwrap();
            }
        })
        .unwrap();
        worker.submit(1);
        assert_eq!(started_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
        worker.submit(2);
        worker.submit(3);
        resume_tx.send(()).unwrap();
        assert_eq!(started_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 3);
        worker.submit(4);
        worker.clear();
        drop(worker);
        resume_tx.send(()).unwrap();
        assert!(started_rx.recv_timeout(Duration::from_secs(2)).is_err());
    }
}
