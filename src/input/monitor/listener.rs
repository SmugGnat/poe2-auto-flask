//! Low-level Windows notifications execute on our own message thread. These
//! passive hooks are never injected into the game and always pass input on.
use std::cell::RefCell;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId,
    PeekMessageW, PostThreadMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx,
    EVENT_SYSTEM_FOREGROUND, HHOOK, HOOKPROC, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, MSG, MSLLHOOKSTRUCT,
    PM_NOREMOVE, WH_KEYBOARD_LL, WH_MOUSE_LL, WINDOWS_HOOK_ID, WINEVENT_OUTOFCONTEXT, WM_APP,
    WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_QUIT, WM_RBUTTONDOWN,
    WM_RBUTTONUP, WM_SYSKEYUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
};

use super::{io, Instant, Registry};
use crate::input::{key_is_down, mouse_flags, INPUT_TAG};

const CONFIGURE: u32 = WM_APP + 41;

struct Context {
    registry: Arc<Mutex<Registry>>,
    lost: Arc<AtomicBool>,
}
thread_local! { static CONTEXT: RefCell<Option<Context>> = const { RefCell::new(None) }; }

pub(super) struct Listener {
    id: u32,
    thread: Option<JoinHandle<()>>,
    alive: Arc<AtomicBool>,
}

impl Listener {
    pub fn spawn(registry: Arc<Mutex<Registry>>, lost: Arc<AtomicBool>) -> io::Result<Self> {
        let (ready, received) = mpsc::sync_channel(1);
        let alive = Arc::new(AtomicBool::new(true));
        let running = Arc::clone(&alive);
        let thread = thread::Builder::new()
            .name("rule-input".into())
            .spawn(move || unsafe {
                let mut msg = MSG::default();
                PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
                CONTEXT.with(|slot| {
                    *slot.borrow_mut() = Some(Context {
                        registry: Arc::clone(&registry),
                        lost,
                    })
                });
                let foreground = SetWinEventHook(
                    EVENT_SYSTEM_FOREGROUND,
                    EVENT_SYSTEM_FOREGROUND,
                    null_mut(),
                    Some(focus_changed),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                );
                if foreground.is_null() {
                    let _ = ready.send(Err(io::Error::last_os_error()));
                    return;
                }
                let _ = ready.send(Ok(GetCurrentThreadId()));
                let mut keyboard = null_mut();
                let mut mouse = null_mut();
                while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                    if msg.message == CONFIGURE {
                        // Configuration is not an input callback. Wait for a brief
                        // observer lock rather than dropping the only request.
                        let demand = {
                            let Ok(registry) = registry.lock() else { break };
                            let mut keyboard = false;
                            let mut mouse = false;
                            for watch in registry.watches.values() {
                                for key in watch.states.keys() {
                                    if mouse_flags(key.vk).is_some() {
                                        mouse = true;
                                    } else {
                                        keyboard = true;
                                    }
                                    keyboard |= key.modifier != crate::input::KeyModifier::None;
                                }
                            }
                            (keyboard, mouse)
                        };
                        configure_hook(&mut keyboard, demand.0, WH_KEYBOARD_LL, Some(key_event));
                        configure_hook(&mut mouse, demand.1, WH_MOUSE_LL, Some(mouse_event));
                        {
                            let Ok(mut registry) = registry.lock() else {
                                break;
                            };
                            for watch in registry.watches.values_mut() {
                                watch.ready = watch.states.keys().all(|key| {
                                    let available = if mouse_flags(key.vk).is_some() {
                                        !mouse.is_null()
                                    } else {
                                        !keyboard.is_null()
                                    };
                                    available
                                        && (key.modifier == crate::input::KeyModifier::None
                                            || !keyboard.is_null())
                                });
                            }
                        }
                        if (demand.0 && keyboard.is_null()) || (demand.1 && mouse.is_null()) {
                            break;
                        }
                        update_focus();
                    } else {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                running.store(false, Ordering::Release);
                with_registry(|registry| {
                    for watch in registry.watches.values_mut() {
                        watch.ready = false;
                    }
                });
                if !keyboard.is_null() {
                    UnhookWindowsHookEx(keyboard);
                }
                if !mouse.is_null() {
                    UnhookWindowsHookEx(mouse);
                }
                UnhookWinEvent(foreground);
                CONTEXT.with(|slot| *slot.borrow_mut() = None);
            })?;
        match received.recv() {
            Ok(Ok(id)) => Ok(Self {
                id,
                thread: Some(thread),
                alive,
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(error) => {
                let _ = thread.join();
                Err(io::Error::other(error))
            }
        }
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    pub fn configure(&self) {
        unsafe {
            PostThreadMessageW(self.id, CONFIGURE, 0, 0);
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        unsafe {
            PostThreadMessageW(self.id, WM_QUIT, 0, 0);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

unsafe fn configure_hook(
    hook: &mut HHOOK,
    wanted: bool,
    kind: WINDOWS_HOOK_ID,
    callback: HOOKPROC,
) {
    if wanted && hook.is_null() {
        *hook = SetWindowsHookExW(kind, callback, GetModuleHandleW(null_mut()), 0);
    }
    if !wanted && !hook.is_null() {
        UnhookWindowsHookEx(*hook);
        *hook = null_mut();
    }
}

fn with_registry<T>(apply: impl FnOnce(&mut Registry) -> T) -> Option<T> {
    CONTEXT.with(|slot| {
        let slot = slot.borrow();
        let context = slot.as_ref()?;
        let result = match context.registry.try_lock() {
            Ok(mut registry) => Some(apply(&mut registry)),
            Err(_) => {
                context.lost.store(true, Ordering::Release);
                None
            }
        };
        result
    })
}

fn foreground_pid() -> u32 {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
    }
    pid
}

fn update_focus() {
    let pid = foreground_pid();
    with_registry(|registry| {
        for watch in registry.watches.values_mut() {
            watch.focus(pid == watch.pid, Instant::now(), key_is_down);
        }
    });
}

unsafe extern "system" fn focus_changed(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    // Use this transition's HWND even if another focus change is already
    // queued. A brief away-and-back must still invalidate the old context.
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    with_registry(|registry| {
        for watch in registry.watches.values_mut() {
            watch.focus(pid == watch.pid, Instant::now(), key_is_down);
        }
    });
}

fn event(vk: u16, down: bool) {
    let pid = foreground_pid();
    let now = Instant::now();
    with_registry(|registry| {
        for watch in registry.watches.values_mut() {
            watch.focus(pid == watch.pid, now, key_is_down);
            watch.event(vk, down, now);
        }
    });
}

unsafe extern "system" fn key_event(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code >= 0 {
        let input = &*(data as *const KBDLLHOOKSTRUCT);
        if let Some(vk) = keyboard_key(input) {
            event(vk, !matches!(message as u32, WM_KEYUP | WM_SYSKEYUP));
        }
    }
    CallNextHookEx(null_mut(), code, message, data)
}

fn keyboard_key(input: &KBDLLHOOKSTRUCT) -> Option<u16> {
    if input.dwExtraInfo == INPUT_TAG || input.vkCode > 255 {
        return None;
    }
    let extended = input.flags & LLKHF_EXTENDED != 0;
    let vk = match input.vkCode as u16 {
        0x10 => {
            if input.scanCode == 0x36 {
                0xA1
            } else {
                0xA0
            }
        }
        0x11 => {
            if extended {
                0xA3
            } else {
                0xA2
            }
        }
        0x12 => {
            if extended {
                0xA5
            } else {
                0xA4
            }
        }
        vk if !extended && matches!(vk, 0x0C | 0x21..=0x28 | 0x2D | 0x2E) => {
            // Standard keyboard scan codes keep numpad digits distinct even
            // when Num Lock turns them into navigation messages.
            match input.scanCode {
                0x52 => 0x60,
                0x4F => 0x61,
                0x50 => 0x62,
                0x51 => 0x63,
                0x4B => 0x64,
                0x4C => 0x65,
                0x4D => 0x66,
                0x47 => 0x67,
                0x48 => 0x68,
                0x49 => 0x69,
                0x53 => 0x6E,
                _ => vk,
            }
        }
        vk => vk,
    };
    Some(vk)
}

unsafe extern "system" fn mouse_event(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code >= 0 {
        let input = &*(data as *const MSLLHOOKSTRUCT);
        let button = match message as u32 {
            WM_LBUTTONDOWN => Some((1, true)),
            WM_LBUTTONUP => Some((1, false)),
            WM_RBUTTONDOWN => Some((2, true)),
            WM_RBUTTONUP => Some((2, false)),
            WM_MBUTTONDOWN => Some((4, true)),
            WM_MBUTTONUP => Some((4, false)),
            WM_XBUTTONDOWN | WM_XBUTTONUP => Some((
                if input.mouseData >> 16 == 1 { 5 } else { 6 },
                message as u32 == WM_XBUTTONDOWN,
            )),
            _ => None,
        };
        if input.dwExtraInfo != INPUT_TAG {
            if let Some((vk, down)) = button {
                event(vk, down);
            }
        }
    }
    CallNextHookEx(null_mut(), code, message, data)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decoding_excludes_our_outputs_and_preserves_sides_and_numpad_identity() {
        let mut input = KBDLLHOOKSTRUCT {
            vkCode: 81,
            dwExtraInfo: INPUT_TAG,
            ..Default::default()
        };
        assert_eq!(keyboard_key(&input), None);
        input.dwExtraInfo = 0;
        assert_eq!(keyboard_key(&input), Some(81));
        input.vkCode = 0x11;
        input.flags = LLKHF_EXTENDED;
        assert_eq!(keyboard_key(&input), Some(0xA3));
        input.vkCode = 0x2D;
        input.scanCode = 0x52;
        input.flags = 0;
        assert_eq!(keyboard_key(&input), Some(0x60));
        input.flags = LLKHF_EXTENDED;
        assert_eq!(keyboard_key(&input), Some(0x2D));
    }
}
