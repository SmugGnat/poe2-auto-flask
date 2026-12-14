use std::cell::Cell;

use windows_sys::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, GetWindowLongW,
    RegisterClassW, SendMessageW, SetWindowLongPtrW, SetWindowLongW, CREATESTRUCTW, GWLP_USERDATA,
    GWL_STYLE, NCCALCSIZE_PARAMS, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCCREATE, WM_NCPAINT, WNDCLASSW,
    WS_CAPTION, WS_OVERLAPPEDWINDOW,
};

use super::*;

#[test]
fn fullscreen_coverage_does_not_suspend_a_second_monitor_ui() {
    let game = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    assert!(covers(
        game,
        RECT {
            left: 200,
            top: 100,
            right: 980,
            bottom: 652
        }
    ));
    assert!(!covers(
        game,
        RECT {
            left: 1800,
            top: 100,
            right: 2580,
            bottom: 652
        }
    ));
    assert!(!covers(
        game,
        RECT {
            left: -1280,
            top: 100,
            right: -500,
            bottom: 652
        }
    ));
}

#[derive(Default)]
struct FrameMessages {
    activation: Cell<Option<(WPARAM, LPARAM)>>,
    paint_count: Cell<usize>,
    calculate_count: Cell<usize>,
}

struct TestWindow {
    hwnd: HWND,
    messages: Box<FrameMessages>,
}

impl TestWindow {
    fn new() -> Self {
        unsafe extern "system" fn proc(
            hwnd: HWND,
            message: u32,
            wparam: WPARAM,
            lparam: LPARAM,
        ) -> LRESULT {
            unsafe {
                if message == WM_NCCREATE {
                    let creation = &*(lparam as *const CREATESTRUCTW);
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, creation.lpCreateParams as isize);
                }
                let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const FrameMessages;
                if let Some(state) = state.as_ref() {
                    match message {
                        WM_NCACTIVATE => {
                            state.activation.set(Some((wparam, lparam)));
                            return 1;
                        }
                        WM_NCPAINT => {
                            state.paint_count.set(state.paint_count.get() + 1);
                            return 0;
                        }
                        WM_NCCALCSIZE => {
                            state.calculate_count.set(state.calculate_count.get() + 1);
                        }
                        _ => {}
                    }
                }
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
        }
        let class = "AutoFlaskFrameTests\0".encode_utf16().collect::<Vec<_>>();
        let messages = Box::<FrameMessages>::default();
        let hwnd = unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let atom = RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..Default::default()
            });
            assert!(atom != 0 || GetLastError() == ERROR_CLASS_ALREADY_EXISTS);
            CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                20,
                20,
                400,
                300,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                messages.as_ref() as *const FrameMessages as *const _,
            )
        };
        assert!(!hwnd.is_null(), "{}", io::Error::last_os_error());
        Self { hwnd, messages }
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.hwnd) };
    }
}

#[test]
fn native_frame_activation_preserves_focus_notification_without_repainting_caption() {
    let window = TestWindow::new();
    prepare_window_handle(window.hwnd, false, true).unwrap();
    for active in [0, 1] {
        let result = unsafe { SendMessageW(window.hwnd, WM_NCACTIVATE, active, 0) };
        assert_eq!(window.messages.activation.get(), Some((active, -1)));
        assert_eq!(result, 1); // Deactivation must still be allowed.
    }
}

#[test]
fn native_frame_does_not_paint_or_reserve_space_for_system_decorations() {
    let window = TestWindow::new();
    prepare_window_handle(window.hwnd, false, true).unwrap();
    window.messages.paint_count.set(0);
    window.messages.calculate_count.set(0);
    let mut rect = RECT {
        left: 20,
        top: 30,
        right: 420,
        bottom: 330,
    };
    unsafe {
        SendMessageW(window.hwnd, WM_NCPAINT, 1, 0);
        SendMessageW(
            window.hwnd,
            WM_NCCALCSIZE,
            0,
            &mut rect as *mut RECT as isize,
        );
    }
    assert_eq!(window.messages.paint_count.get(), 0);
    assert_eq!(window.messages.calculate_count.get(), 0);
    assert_eq!(
        (rect.left, rect.top, rect.right, rect.bottom),
        (20, 30, 420, 330)
    );
    let mut params = NCCALCSIZE_PARAMS {
        rgrc: [rect; 3],
        ..Default::default()
    };
    unsafe {
        SendMessageW(
            window.hwnd,
            WM_NCCALCSIZE,
            1,
            &mut params as *mut _ as isize,
        );
    }
    assert_eq!(window.messages.calculate_count.get(), 1);
}

#[test]
fn native_caption_stays_removed_when_window_styles_are_reapplied() {
    let window = TestWindow::new();
    prepare_window_handle(window.hwnd, false, true).unwrap();
    unsafe {
        let style = GetWindowLongW(window.hwnd, GWL_STYLE) as u32;
        assert_eq!(style & WS_CAPTION, 0);
        SetWindowLongW(window.hwnd, GWL_STYLE, (style | WS_CAPTION) as i32);
        assert_eq!(
            GetWindowLongW(window.hwnd, GWL_STYLE) as u32 & WS_CAPTION,
            0
        );
    }
}

#[test]
fn wine_frame_messages_keep_the_existing_behavior() {
    let window = TestWindow::new();
    prepare_window_handle(window.hwnd, false, false).unwrap();
    window.messages.paint_count.set(0);
    window.messages.calculate_count.set(0);
    let mut rect = RECT {
        left: 20,
        top: 30,
        right: 420,
        bottom: 330,
    };
    unsafe {
        SendMessageW(window.hwnd, WM_NCACTIVATE, 0, 0);
        SendMessageW(window.hwnd, WM_NCPAINT, 1, 0);
        SendMessageW(
            window.hwnd,
            WM_NCCALCSIZE,
            0,
            &mut rect as *mut RECT as isize,
        );
    }
    assert_eq!(window.messages.activation.get(), Some((0, 0)));
    assert_eq!(window.messages.paint_count.get(), 1);
    assert_eq!(window.messages.calculate_count.get(), 1);
}
