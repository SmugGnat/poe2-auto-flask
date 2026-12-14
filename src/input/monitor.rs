//! Demand-driven, process-scoped input observation. The listener never blocks
//! input or runs game readers. Automation and editor inspection own separate leases.
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use super::condition::{InputCondition, InputMode};
use super::{keys, KeyBinding};

mod listener;

const MAX_EDGE_AGE: Duration = Duration::from_millis(200);

#[derive(Clone, Default)]
struct Tracked {
    down: bool,
    down_since: Option<Instant>,
    pressed: Option<(Instant, u64)>,
    released: Option<(Instant, u64)>,
}

#[derive(Clone)]
pub struct InputFrame {
    epoch: u64,
    since: u64,
    sequence: u64,
    sampled_at: Instant,
    states: BTreeMap<KeyBinding, Tracked>,
}

impl InputFrame {
    pub fn read(&self, condition: &InputCondition) -> Option<f64> {
        let binding = KeyBinding::parse_input(&condition.key).ok()?;
        let state = self.states.get(&binding)?;
        let edge = |event: Option<(Instant, u64)>| {
            event.is_some_and(|(at, seq)| {
                seq > self.since
                    && seq <= self.sequence
                    && self.sampled_at.saturating_duration_since(at) <= MAX_EDGE_AGE
            })
        };
        let matched = match condition.mode {
            InputMode::Down => state.down,
            InputMode::Up => !state.down,
            InputMode::Held => {
                state.down
                    && state.down_since.is_some_and(|at| {
                        self.sampled_at.saturating_duration_since(at)
                            >= Duration::from_millis(u64::from(condition.duration_ms))
                    })
            }
            InputMode::Pressed if condition.duration_ms == 0 => edge(state.pressed),
            InputMode::Pressed => state.pressed.is_some_and(|(at, _)| {
                self.sampled_at.saturating_duration_since(at)
                    <= Duration::from_millis(u64::from(condition.duration_ms))
            }),
            InputMode::Released => edge(state.released),
        };
        Some(if matched { 1.0 } else { 0.0 })
    }

    pub fn describe(&self, condition: &InputCondition) -> String {
        let Some(state) = KeyBinding::parse_input(&condition.key)
            .ok()
            .and_then(|key| self.states.get(&key))
        else {
            return "Input unavailable".into();
        };
        let mut label = if state.down { "Down" } else { "Up" }.to_owned();
        if let Some(at) = state.down_since.filter(|_| state.down) {
            label.push_str(&format!(
                " · Held {} ms",
                self.sampled_at.saturating_duration_since(at).as_millis()
            ));
        }
        if let Some((at, _)) = state.pressed {
            label.push_str(&format!(
                " · Last Press {} ms ago",
                self.sampled_at.saturating_duration_since(at).as_millis()
            ));
        }
        label
    }
}

struct Watch {
    pid: u32,
    epoch: u64,
    sequence: u64,
    focused: bool,
    ready: bool,
    keys: [bool; 256],
    wanted: [bool; 256],
    states: BTreeMap<KeyBinding, Tracked>,
    last_game: Option<InputFrame>,
}

impl Watch {
    fn new(pid: u32, bindings: &[KeyBinding]) -> Self {
        let mut wanted = [false; 256];
        for &binding in bindings {
            for vk in std::iter::once(binding.vk).chain(keys::modifiers(binding)) {
                wanted[usize::from(vk)] = true;
                for &side in sides(vk) {
                    wanted[usize::from(side)] = true;
                }
            }
        }
        Self {
            pid,
            epoch: 1,
            sequence: 0,
            focused: false,
            ready: false,
            keys: [false; 256],
            wanted,
            states: bindings
                .iter()
                .map(|&key| (key, Tracked::default()))
                .collect(),
            last_game: None,
        }
    }

    fn frame(&self, since: u64, now: Instant) -> Option<InputFrame> {
        (self.focused && self.ready).then(|| InputFrame {
            epoch: self.epoch,
            since,
            sequence: self.sequence,
            sampled_at: now,
            states: self.states.clone(),
        })
    }

    fn focus(&mut self, focused: bool, now: Instant, mut down: impl FnMut(u16) -> bool) {
        if focused == self.focused {
            return;
        }
        if !focused {
            self.last_game = self.frame(self.sequence, now);
        }
        self.focused = focused;
        self.epoch = self.epoch.wrapping_add(1);
        self.keys.fill(false);
        for state in self.states.values_mut() {
            *state = Tracked::default();
        }
        if focused {
            let wanted: BTreeSet<_> = self
                .states
                .keys()
                .flat_map(|&key| std::iter::once(key.vk).chain(keys::modifiers(key)))
                .collect();
            for vk in wanted {
                self.keys[usize::from(vk)] = down(vk);
                for &side in sides(vk) {
                    self.keys[usize::from(side)] = down(side);
                }
            }
            self.update(now, false);
        }
    }

    fn event(&mut self, vk: u16, down: bool, now: Instant) {
        if !self.focused || vk > 255 || !self.wanted[usize::from(vk)] {
            return;
        }
        if self.keys[usize::from(vk)] == down {
            return;
        }
        self.keys[usize::from(vk)] = down;
        for generic in [0x10, 0x11, 0x12] {
            if sides(generic).contains(&vk) {
                self.keys[usize::from(generic)] = sides(generic)
                    .iter()
                    .any(|&side| self.keys[usize::from(side)]);
            }
        }
        self.sequence = self.sequence.wrapping_add(1);
        self.update(now, true);
    }

    fn update(&mut self, now: Instant, event: bool) {
        for (&binding, state) in &mut self.states {
            let down = self.keys[usize::from(binding.vk)]
                && keys::modifiers(binding).all(|vk| {
                    if vk == 0x5B {
                        self.keys[0x5B] || self.keys[0x5C]
                    } else {
                        self.keys[usize::from(vk)]
                    }
                });
            if down != state.down {
                state.down = down;
                state.down_since = down.then_some(now);
                if event {
                    if down {
                        state.pressed = Some((now, self.sequence));
                    } else {
                        state.released = Some((now, self.sequence));
                    }
                }
            }
        }
    }
}

fn sides(vk: u16) -> &'static [u16] {
    match vk {
        0x10 => &[0xA0, 0xA1],
        0x11 => &[0xA2, 0xA3],
        0x12 => &[0xA4, 0xA5],
        0x5B => &[0x5B, 0x5C],
        _ => &[],
    }
}

#[derive(Default)]
struct Registry {
    next_id: u64,
    watches: BTreeMap<u64, Watch>,
}

struct Service {
    registry: Arc<Mutex<Registry>>,
    lost: Arc<AtomicBool>,
    thread: listener::Listener,
}

fn service() -> io::Result<Arc<Service>> {
    static SERVICE: OnceLock<Mutex<Weak<Service>>> = OnceLock::new();
    let mut slot = SERVICE
        .get_or_init(Mutex::default)
        .lock()
        .map_err(|_| io::Error::other("Input observer unavailable"))?;
    if let Some(service) = slot.upgrade() {
        return Ok(service);
    }
    let registry = Arc::new(Mutex::new(Registry::default()));
    let lost = Arc::new(AtomicBool::new(false));
    let service = Arc::new(Service {
        thread: listener::Listener::spawn(Arc::clone(&registry), Arc::clone(&lost))?,
        registry,
        lost,
    });
    *slot = Arc::downgrade(&service);
    Ok(service)
}

/// A bounded lease; dropping the last one stops the listener thread.
pub struct InputCapture {
    service: Arc<Service>,
    id: u64,
    pid: u32,
    bindings: Vec<KeyBinding>,
    cursor: u64,
    epoch: u64,
}

impl InputCapture {
    pub fn is_healthy(&self) -> bool {
        self.service.thread.is_alive()
    }
    pub fn new(pid: u32, mut bindings: Vec<KeyBinding>) -> io::Result<Self> {
        bindings.sort_unstable();
        bindings.dedup();
        if pid == 0 || bindings.is_empty() || bindings.len() > 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid input observation request",
            ));
        }
        let service = service()?;
        let id = {
            let mut registry = service
                .registry
                .lock()
                .map_err(|_| io::Error::other("Input observer unavailable"))?;
            if registry.watches.len() >= 8 {
                return Err(io::Error::other("Too many input observers"));
            }
            registry.next_id = registry.next_id.wrapping_add(1);
            let id = registry.next_id;
            registry.watches.insert(id, Watch::new(pid, &bindings));
            id
        };
        service.thread.configure();
        Ok(Self {
            service,
            id,
            pid,
            bindings,
            cursor: 0,
            epoch: 0,
        })
    }

    /// Physical levels exclude our tagged output. Used only while owning a hold.
    pub(crate) fn levels(&self) -> Option<[bool; 256]> {
        if self.service.lost.load(Ordering::Acquire)
            || !self.is_healthy()
            || !super::is_process_foreground(self.pid)
        {
            return None;
        }
        let registry = self.service.registry.try_lock().ok()?;
        let watch = registry.watches.get(&self.id)?;
        (watch.focused && watch.ready).then_some(watch.keys)
    }

    pub fn matches(&self, pid: u32, bindings: &[KeyBinding]) -> bool {
        self.pid == pid
            && self.bindings.len() == bindings.len()
            && bindings
                .iter()
                .all(|key| self.bindings.binary_search(key).is_ok())
    }

    pub fn frame(&mut self) -> Option<InputFrame> {
        if self.service.lost.swap(false, Ordering::AcqRel) {
            if let Ok(mut registry) = self.service.registry.lock() {
                for watch in registry.watches.values_mut() {
                    watch.focus(false, Instant::now(), |_| false);
                    watch.last_game = None;
                }
            }
            self.service.thread.configure();
            return None;
        }
        if !super::is_process_foreground(self.pid) {
            return None;
        }
        let registry = self.service.registry.try_lock().ok()?;
        let watch = registry.watches.get(&self.id)?;
        let since = if self.epoch == watch.epoch {
            self.cursor
        } else {
            0
        };
        let frame = watch.frame(since, Instant::now())?;
        self.cursor = watch.sequence;
        self.epoch = watch.epoch;
        Some(frame)
    }

    pub fn refresh(&self, original: &InputFrame) -> Option<InputFrame> {
        if self.service.lost.load(Ordering::Acquire) || !super::is_process_foreground(self.pid) {
            return None;
        }
        let registry = self.service.registry.try_lock().ok()?;
        let watch = registry.watches.get(&self.id)?;
        if watch.epoch != original.epoch {
            return None;
        }
        let mut frame = watch.frame(original.since, Instant::now())?;
        frame.sequence = original.sequence;
        // A dropped notification must not leave a stale held/up state capable
        // of authorizing input. Polling verifies levels, never creates edges.
        if frame.states.iter().any(|(&binding, state)| {
            let down = super::key_is_down(binding.vk)
                && keys::modifiers(binding).all(|vk| {
                    if vk == 0x5B {
                        super::key_is_down(0x5B) || super::key_is_down(0x5C)
                    } else {
                        super::key_is_down(vk)
                    }
                });
            down != state.down
        }) {
            return None;
        }
        Some(frame)
    }

    pub fn discard_edges(&mut self) {
        if let Ok(registry) = self.service.registry.try_lock() {
            if let Some(watch) = registry.watches.get(&self.id) {
                self.cursor = watch.sequence;
                self.epoch = watch.epoch;
            }
        }
    }

    pub fn reset(&mut self) {
        if let Ok(mut registry) = self.service.registry.lock() {
            if let Some(watch) = registry.watches.get_mut(&self.id) {
                watch.focus(false, Instant::now(), |_| false);
                watch.last_game = None;
            }
        }
        self.service.thread.configure();
    }

    /// Last gameplay sample is diagnostic only, never an authorization frame.
    pub fn diagnostic(&self) -> Option<(InputFrame, Duration)> {
        if self.service.lost.load(Ordering::Acquire) {
            return None;
        }
        let registry = self.service.registry.try_lock().ok()?;
        let watch = registry.watches.get(&self.id)?;
        if let Some(frame) = watch
            .frame(0, Instant::now())
            .filter(|_| super::is_process_foreground(self.pid))
        {
            return Some((frame, Duration::ZERO));
        }
        let frame = watch.last_game.clone()?;
        let age = frame.sampled_at.elapsed().max(Duration::from_nanos(1));
        Some((frame, age))
    }
}

impl Drop for InputCapture {
    fn drop(&mut self) {
        if let Ok(mut registry) = self.service.registry.lock() {
            registry.watches.remove(&self.id);
        }
        self.service.thread.configure();
    }
}

#[cfg(test)]
mod tests;
