//! Owned key holds with a short renewal lease. No game reads run on this thread.
use std::io;
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::monitor::InputCapture;
use super::{
    binding_input, is_process_foreground, key_is_down, keys, send_inputs, KeyBinding, KeyModifier,
};

const LEASE: Duration = Duration::from_millis(500);
const WATCH_INTERVAL: Duration = Duration::from_millis(20);
pub(crate) const MAX_HOLD: Duration = Duration::from_secs(30);

pub(crate) struct HeldInput {
    renew: mpsc::SyncSender<Instant>,
    thread: Option<JoinHandle<()>>,
    physical: Option<Arc<InputCapture>>,
}

pub(crate) struct PreparedHold {
    pid: u32,
    binding: KeyBinding,
    physical: Arc<InputCapture>,
}

impl PreparedHold {
    pub(crate) fn new(pid: u32, binding: KeyBinding) -> io::Result<Self> {
        let mut watched = vec![binding.vk, 0x10, 0x11, 0x12, 0x5B, 0x5C];
        watched.extend(keys::modifiers(binding));
        let mut physical = InputCapture::new(
            pid,
            watched
                .into_iter()
                .map(|vk| KeyBinding {
                    vk,
                    modifier: KeyModifier::None,
                })
                .collect(),
        )?;
        // Listener setup is asynchronous. Bound startup and fail closed if it
        // cannot establish physical ownership before sending any key down.
        let ready_by = Instant::now() + Duration::from_millis(50);
        while physical.frame().is_none() || physical.levels().is_none() {
            if Instant::now() >= ready_by {
                return Err(io::Error::other("Hold input observer unavailable"));
            }
            thread::sleep(Duration::from_millis(1));
        }
        Ok(Self {
            pid,
            binding,
            physical: Arc::new(physical),
        })
    }

    pub(crate) fn start(self) -> io::Result<HeldInput> {
        let Self {
            pid,
            binding,
            physical,
        } = self;
        let levels = physical
            .levels()
            .ok_or_else(|| io::Error::other("Hold input observer unavailable"))?;
        if manual_override(binding, &levels)
            || key_is_down(binding.vk)
            || !is_process_foreground(pid)
            || !binding.pointer_targets(pid)
        {
            return Err(io::Error::other("Hold input is already in use"));
        }
        let mut owned = OwnedKeys {
            keys: Vec::new(),
            physical: Some(Arc::clone(&physical)),
        };
        let pressed = keys::modifiers(binding)
            .filter(|&vk| !levels[usize::from(vk)] && !key_is_down(vk))
            .chain(std::iter::once(binding.vk));
        for vk in pressed {
            // Retain ownership before attempting delivery, including a partial
            // failure. Drop sends only releases, never another press.
            owned.keys.push(vk);
            send_inputs(&[binding_input(vk, false)])?;
        }
        let (renew, received) = mpsc::sync_channel(1);
        let watch = Arc::clone(&physical);
        let thread = thread::Builder::new()
            .name("skill-hold".into())
            .spawn(move || {
                let started = Instant::now();
                let mut renewed = started;
                loop {
                    match received.recv_timeout(WATCH_INTERVAL) {
                        Ok(validated_at) => renewed = validated_at,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                    let now = Instant::now();
                    if expired(started, renewed, now)
                        || !is_process_foreground(pid)
                        || !binding.pointer_targets(pid)
                        || keys::modifiers(binding).any(|vk| !key_is_down(vk))
                        || watch
                            .levels()
                            .is_none_or(|levels| manual_override(binding, &levels))
                    {
                        break;
                    }
                }
                drop(owned);
            })?;
        Ok(HeldInput {
            renew,
            thread: Some(thread),
            physical: Some(physical),
        })
    }
}

impl HeldInput {
    #[cfg(test)]
    pub(crate) fn test_guard(releases: Arc<std::sync::atomic::AtomicUsize>) -> Self {
        let (renew, receiver) = mpsc::sync_channel(1);
        let thread = thread::spawn(move || {
            while receiver.recv().is_ok() {}
            releases.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        Self {
            renew,
            thread: Some(thread),
            physical: None,
        }
    }

    pub(crate) fn renew(&self) -> bool {
        self.thread
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
            && !matches!(
                self.renew.try_send(Instant::now()),
                Err(mpsc::TrySendError::Disconnected(_))
            )
    }

    pub(crate) fn control_is_down(&self) -> bool {
        self.physical
            .as_ref()
            .and_then(|capture| capture.levels())
            .is_none_or(|levels| levels[0x11])
    }
}

impl Drop for HeldInput {
    fn drop(&mut self) {
        // Disconnect before joining; normal cancellation releases immediately.
        let (replacement, _) = mpsc::sync_channel(1);
        drop(std::mem::replace(&mut self.renew, replacement));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[derive(Default)]
struct OwnedKeys {
    keys: Vec<u16>,
    physical: Option<Arc<InputCapture>>,
}

impl Drop for OwnedKeys {
    fn drop(&mut self) {
        let physical = self.physical.as_ref().and_then(|capture| capture.levels());
        let release: Vec<_> = release_keys(&self.keys, physical.as_ref())
            .into_iter()
            .map(|vk| binding_input(vk, true))
            .collect();
        if !release.is_empty() {
            for attempt in 0..3 {
                if send_inputs(&release).is_ok() {
                    return;
                }
                if attempt < 2 {
                    thread::sleep(WATCH_INTERVAL);
                }
            }
            eprintln!("Could not release held skill input");
        }
    }
}

fn release_keys(owned: &[u16], physical: Option<&[bool; 256]>) -> Vec<u16> {
    owned
        .iter()
        .rev()
        .copied()
        .filter(|&vk| physical.is_none_or(|levels| !levels[usize::from(vk)]))
        .collect()
}

fn manual_override(binding: KeyBinding, physical: &[bool; 256]) -> bool {
    let modifiers: Vec<_> = keys::modifiers(binding).collect();
    physical[usize::from(binding.vk)]
        || physical[0x11]
        || physical[0x5B]
        || physical[0x5C]
        || (physical[0x10] && !modifiers.contains(&0x10))
        || (physical[0x12] && !modifiers.contains(&0x12))
}

fn expired(started: Instant, renewed: Instant, now: Instant) -> bool {
    now.saturating_duration_since(renewed) >= LEASE
        || now.saturating_duration_since(started) >= MAX_HOLD
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stalled_updates_and_absolute_limit_expire_the_hold() {
        let now = Instant::now();
        assert!(!expired(now, now, now + LEASE - Duration::from_millis(1)));
        assert!(expired(now, now, now + LEASE));
        assert!(!expired(
            now,
            now + Duration::from_secs(10),
            now + Duration::from_secs(10)
        ));
        assert!(expired(now, now + MAX_HOLD, now + MAX_HOLD));
    }
    #[test]
    fn releases_only_owned_keys_in_reverse_order_and_preserves_physical_holds() {
        let mut physical = [false; 256];
        physical[0x11] = true;
        assert_eq!(release_keys(&[0x11, 81], Some(&physical)), vec![81]);
        assert_eq!(release_keys(&[0x11, 81], None), vec![81, 0x11]);
        assert_eq!(release_keys(&[], None), Vec::<u16>::new());
        physical[81] = true;
        assert!(release_keys(&[0x11, 81], Some(&physical)).is_empty());
    }

    #[test]
    fn physical_control_cancels_even_ctrl_bound_channels_but_tagged_output_is_not_physical() {
        let binding = KeyBinding::parse_input("Ctrl+Q").unwrap();
        let mut physical = [false; 256];
        assert!(!manual_override(binding, &physical));
        physical[0x11] = true;
        assert!(manual_override(binding, &physical));
        physical[0x11] = false;
        physical[0x10] = true;
        assert!(manual_override(binding, &physical));
        physical[0x10] = false;
        physical[81] = true;
        assert!(manual_override(binding, &physical));
        let shift = KeyBinding::parse_input("Shift+Q").unwrap();
        physical[81] = false;
        physical[0x10] = true;
        assert!(!manual_override(shift, &physical));
    }
}
