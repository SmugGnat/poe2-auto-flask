//! Native window setup, console attachment and per-configuration-directory instance ownership.
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::Path;
use std::ptr::null;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use slint::winit_030::WinitWindowAccessor;
use slint::ComponentHandle;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Console::{
    AllocConsole, AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, SetEvent, WaitForSingleObject,
};

use crate::{AppWindow, Presentation};

pub(super) fn native_handle(
    window: &slint::Window,
) -> Option<windows_sys::Win32::Foundation::HWND> {
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    window
        .with_winit_window(|native| {
            let handle = native.window_handle().ok()?;
            match handle.as_raw() {
                RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as _),
                _ => None,
            }
        })
        .flatten()
}

pub fn activate_window(window: &slint::Window) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };
    if let Some(hwnd) = native_handle(window) {
        // SAFETY: This is our own window and the call follows a tray action.
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            BringWindowToTop(hwnd);
            SetForegroundWindow(hwnd);
        }
    }
}

pub fn prepare_window(window: &slint::Window) -> io::Result<()> {
    prepare_native_window(window, false)
}

pub fn prepare_popup(window: &slint::Window) -> io::Result<()> {
    prepare_native_window(window, true)
}

fn prepare_native_window(window: &slint::Window, popup: bool) -> io::Result<()> {
    let hwnd =
        native_handle(window).ok_or_else(|| io::Error::other("Native window unavailable"))?;
    prepare_window_handle(
        hwnd,
        popup,
        !poe2_auto_flask::platform::running_under_wine(),
    )
}

fn prepare_window_handle(
    hwnd: windows_sys::Win32::Foundation::HWND,
    popup: bool,
    native_windows: bool,
) -> io::Result<()> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        FillRect, GetStockObject, SetDCBrushColor, DC_BRUSH, HDC,
    };
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetWindowLongW, IsIconic, SetWindowLongW, SetWindowPos, GWL_EXSTYLE,
        GWL_STYLE, STYLESTRUCT, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_NOZORDER, WM_ERASEBKGND, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCDESTROY, WM_NCPAINT,
        WM_STYLECHANGING, WS_CAPTION, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_MAXIMIZEBOX,
        WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
    };
    const WINDOW_SUBCLASS: usize = 0xAF110;
    const SUPPRESS_CAPTION: usize = 1;
    const POPUP: usize = 2;
    const POPUP_FRAME: u32 =
        WS_CAPTION | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;

    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        id: usize,
        flags: usize,
    ) -> LRESULT {
        unsafe {
            if flags & SUPPRESS_CAPTION != 0
                && matches!(message, WM_NCACTIVATE | WM_NCPAINT | WM_NCCALCSIZE)
                && IsIconic(hwnd) == 0
            {
                match message {
                    // Winit owns activation/focus bookkeeping. Forward the
                    // notification with Win32's documented no-frame-repaint
                    // parameter so losing focus cannot draw a system caption.
                    WM_NCACTIVATE => return DefSubclassProc(hwnd, message, wparam, -1),
                    WM_NCPAINT => return 0,
                    // Winit handles the TRUE case, including maximized bounds.
                    // Its FALSE case delegates to native frame calculations.
                    WM_NCCALCSIZE if wparam == 0 => return 0,
                    _ => {}
                }
            }
            if message == WM_ERASEBKGND {
                // Winit has no class background brush. An opaque Wine window can
                // expose a white surface between mapping and Slint's first present.
                let dc = wparam as HDC;
                let mut rect = RECT::default();
                if !dc.is_null() && GetClientRect(hwnd, &mut rect) != 0 {
                    // COLORREF is 0x00BBGGRR; match Window.background (#111113).
                    let previous = SetDCBrushColor(dc, 0x00131111);
                    let painted = FillRect(dc, &rect, GetStockObject(DC_BRUSH));
                    SetDCBrushColor(dc, previous);
                    if painted != 0 {
                        return 1;
                    }
                }
            } else if message == WM_STYLECHANGING && lparam != 0 {
                // Winit can reapply window styles when showing or restoring.
                let styles = &mut *(lparam as *mut STYLESTRUCT);
                match wparam as i32 {
                    GWL_STYLE if flags & POPUP != 0 => {
                        styles.styleNew = (styles.styleNew & !POPUP_FRAME) | WS_POPUP;
                    }
                    GWL_STYLE if flags & SUPPRESS_CAPTION != 0 => styles.styleNew &= !WS_CAPTION,
                    GWL_EXSTYLE if flags & POPUP != 0 => {
                        styles.styleNew = (styles.styleNew & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW;
                    }
                    _ => {}
                }
            } else if message == WM_NCDESTROY {
                RemoveWindowSubclass(hwnd, Some(window_proc), id);
            }
            DefSubclassProc(hwnd, message, wparam, lparam)
        }
    }

    let flags = if popup {
        POPUP
    } else if native_windows {
        SUPPRESS_CAPTION
    } else {
        0
    };
    // Install on the UI thread while the HWND is still hidden.
    unsafe {
        if SetWindowSubclass(hwnd, Some(window_proc), WINDOW_SUBCLASS, flags) == 0 {
            return Err(io::Error::last_os_error());
        }
        if popup {
            // Apply the subclass's popup styles before showing the window.
            SetWindowLongW(hwnd, GWL_STYLE, GetWindowLongW(hwnd, GWL_STYLE));
            SetWindowLongW(hwnd, GWL_EXSTYLE, GetWindowLongW(hwnd, GWL_EXSTYLE));
        } else if flags == SUPPRESS_CAPTION {
            // Winit keeps WS_CAPTION on frameless top-level windows for snapping.
            // A native caption can still paint over Slint's custom header.
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            if style & WS_CAPTION != 0
                && (SetWindowLongW(hwnd, GWL_STYLE, (style & !WS_CAPTION) as i32) == 0
                    || SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        0,
                        0,
                        0,
                        0,
                        SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
                    ) == 0)
            {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok(())
}

pub fn repaint(window: &slint::Window) {
    use windows_sys::Win32::Graphics::Gdi::{RedrawWindow, RDW_INVALIDATE, RDW_NOCHILDREN};
    if let Some(hwnd) = native_handle(window) {
        // Wine can discard the presented surface across Alt+Tab without a
        // useful damage region. Slint 1.19 reads GetUpdateRect before painting.
        // Invalidate the whole client once on activation, without a repaint loop.
        unsafe {
            RedrawWindow(
                hwnd,
                null(),
                std::ptr::null_mut(),
                RDW_INVALIDATE | RDW_NOCHILDREN,
            );
        }
        window.request_redraw();
    }
}

pub fn lower_below_fullscreen_game(window: &slint::Window, game_pid: u32) -> bool {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, IsIconic, SetWindowPos,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE,
    };
    if !window.is_visible() || !poe2_auto_flask::platform::running_under_wine() {
        return false;
    }
    let Some(hwnd) = native_handle(window) else {
        return false;
    };
    unsafe {
        let foreground = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(foreground, &mut pid);
        if foreground.is_null()
            || foreground == hwnd
            || pid != game_pid
            || IsIconic(foreground) != 0
        {
            return false;
        }
        let mut game = RECT::default();
        let mut ui = RECT::default();
        let mut monitor = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetWindowRect(foreground, &mut game) == 0
            || GetWindowRect(hwnd, &mut ui) == 0
            || GetMonitorInfoW(
                MonitorFromWindow(foreground, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            ) == 0
        {
            return false;
        }
        let screen = monitor.rcMonitor;
        let fullscreen = covers(game, screen);
        let overlaps = game.left < ui.right
            && game.right > ui.left
            && game.top < ui.bottom
            && game.bottom > ui.top;
        if !fullscreen || !overlaps {
            return false;
        }
        // Adjust only our own window. Preserve activation and Alt+Tab access,
        // and keep a separate-monitor UI available for live stats.
        let lowered = SetWindowPos(
            hwnd,
            foreground,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER,
        ) != 0;
        lowered && covers(game, ui)
    }
}

fn covers(
    outer: windows_sys::Win32::Foundation::RECT,
    inner: windows_sys::Win32::Foundation::RECT,
) -> bool {
    outer.left <= inner.left
        && outer.top <= inner.top
        && outer.right >= inner.right
        && outer.bottom >= inner.bottom
}

pub fn attach_console() {
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) != 0 {
            return;
        }
        let output = GetStdHandle(STD_OUTPUT_HANDLE);
        // Wine and redirected launches can already have inherited output.
        if output.is_null() || output == INVALID_HANDLE_VALUE {
            AllocConsole();
        }
    }
}

struct Handle(HANDLE);
// Windows kernel handles may be used and closed by any process thread.
unsafe impl Send for Handle {}
impl Handle {
    fn wait(&self) -> u32 {
        unsafe { WaitForSingleObject(self.0, u32::MAX) }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

pub struct Instance {
    _mutex: Handle,
    event: usize,
    stopping: Arc<AtomicBool>,
    listener: Option<JoinHandle<()>>,
    signal: Option<Handle>,
}

impl Instance {
    pub fn acquire(root: &Path) -> io::Result<Option<Self>> {
        let mut hasher = DefaultHasher::new();
        root.canonicalize()?
            .to_string_lossy()
            .to_lowercase()
            .hash(&mut hasher);
        let prefix = format!("Local\\PoEAutoFlask-{:016x}", hasher.finish());
        let name = |suffix: &str| -> Vec<u16> {
            format!("{prefix}-{suffix}")
                .encode_utf16()
                .chain(Some(0))
                .collect()
        };
        unsafe {
            let mutex = CreateMutexW(null(), 0, name("owner").as_ptr());
            if mutex.is_null() {
                return Err(io::Error::last_os_error());
            }
            let already_running = GetLastError() == ERROR_ALREADY_EXISTS;
            let mutex = Handle(mutex);
            let event = CreateEventW(null(), 0, 0, name("show").as_ptr());
            if event.is_null() {
                return Err(io::Error::last_os_error());
            }
            let signal = Handle(event);
            if already_running {
                SetEvent(signal.0);
                return Ok(None);
            }
            Ok(Some(Self {
                _mutex: mutex,
                event: event as usize,
                stopping: Arc::new(AtomicBool::new(false)),
                listener: None,
                signal: Some(signal),
            }))
        }
    }

    pub fn listen(&mut self, ui: &AppWindow, presentation: Rc<Presentation>) -> io::Result<()> {
        let weak = ui.as_weak();
        let restore = ui.as_weak();
        // Keep the event-loop-only controller out of the listener thread.
        ui.on_restore_existing(move || {
            if let Some(ui) = restore.upgrade() {
                presentation.show(&ui);
                let _ = ui
                    .window()
                    .with_winit_window(|window| window.focus_window());
            }
        });
        let stopping = self.stopping.clone();
        let signal = self.signal.take().expect("instance listener starts once");
        self.listener = Some(
            thread::Builder::new()
                .name("instance".into())
                .spawn(move || loop {
                    if signal.wait() != WAIT_OBJECT_0 || stopping.load(Ordering::Relaxed) {
                        break;
                    }
                    let weak = weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = weak.upgrade() {
                            ui.invoke_restore_existing();
                        }
                    });
                })?,
        );
        Ok(())
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Relaxed);
        if let Some(listener) = self.listener.take() {
            unsafe {
                SetEvent(self.event as HANDLE);
            }
            let _ = listener.join();
        }
    }
}

#[cfg(test)]
mod tests;
