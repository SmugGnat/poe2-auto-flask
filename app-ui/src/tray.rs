//! Tray lifecycle and actions. On Windows and Proton the popup uses the app's UI scale.

#[derive(Clone, Copy)]
pub enum Action {
    Open,
    Settings,
    Quit,
}

#[cfg(not(windows))]
pub struct Tray {
    _component: crate::AppTray,
}

#[cfg(not(windows))]
impl Tray {
    pub fn new(activate: impl Fn(Action) + 'static) -> Result<Self, slint::PlatformError> {
        let component = crate::AppTray::new()?;
        let activate = std::rc::Rc::new(activate);
        let open = activate.clone();
        let settings = activate.clone();
        component.on_restore_window(move || open(Action::Open));
        component.on_open_settings(move || settings(Action::Settings));
        component.on_quit_app(move || activate(Action::Quit));
        component.show()?;
        Ok(Self {
            _component: component,
        })
    }
}

#[cfg(windows)]
pub use native::Tray;

#[cfg(windows)]
mod native {
    use std::io;
    use std::ptr::{null, null_mut};
    use std::rc::Rc;

    use slint::winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor};
    use slint::{ComponentHandle, PhysicalPosition};
    use windows_sys::core::{w, PCWSTR};
    use windows_sys::Win32::Foundation::{
        GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        CreateRoundRectRgn, DeleteObject, GetMonitorInfoW, MonitorFromPoint, SetWindowRgn,
        MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NINF_KEY,
        NIN_SELECT, NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    use crate::{desktop, TrayMenu};

    use super::Action;

    const CLASS_NAME: PCWSTR = w!("PoEAutoFlaskTray");
    const TRAY_MESSAGE: u32 = WM_APP + 1;
    const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
    const APP_ICON: PCWSTR = 1 as PCWSTR; // Resource ID from build.rs.
    const ACTIONS: [Action; 3] = [Action::Open, Action::Settings, Action::Quit];

    struct State {
        icon: HICON,
        taskbar_created: u32,
        menu: TrayMenu,
        activate: Rc<dyn Fn(Action)>,
    }

    impl State {
        fn notification(&self, hwnd: HWND) -> NOTIFYICONDATAW {
            let mut tooltip = [0; 128];
            for (dest, character) in tooltip.iter_mut().zip("Auto Flask".encode_utf16()) {
                *dest = character;
            }
            NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: 1,
                uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
                uCallbackMessage: TRAY_MESSAGE,
                hIcon: self.icon,
                szTip: tooltip,
                ..Default::default()
            }
        }
    }

    pub struct Tray {
        hwnd: HWND,
        // The hidden notification window keeps this address in GWLP_USERDATA.
        state: Box<State>,
    }

    impl Tray {
        pub fn new(
            activate: impl Fn(Action) + 'static,
        ) -> Result<Self, Box<dyn std::error::Error>> {
            let activate: Rc<dyn Fn(Action)> = Rc::new(activate);
            let menu = create_menu(activate.clone())?;
            let weak = menu.as_weak();
            // Create the popup hidden so it can be shown directly in the tray
            // notification, while Windows is still handling the user's click.
            slint::spawn_local(async move {
                if let Some(menu) = weak.upgrade() {
                    drop(menu.window().winit_window().await);
                }
            })?;
            // SAFETY: The icon, hidden window and callback all belong to the UI
            // thread. The boxed state is detached before destroying the window.
            unsafe {
                let instance = GetModuleHandleW(null());
                let class = WNDCLASSW {
                    lpfnWndProc: Some(window_proc),
                    hInstance: instance,
                    lpszClassName: CLASS_NAME,
                    ..Default::default()
                };
                if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                    return Err(io::Error::last_os_error().into());
                }
                let icon = LoadImageW(
                    instance,
                    APP_ICON,
                    IMAGE_ICON,
                    GetSystemMetrics(SM_CXSMICON),
                    GetSystemMetrics(SM_CYSMICON),
                    0,
                );
                if icon.is_null() {
                    return Err(io::Error::last_os_error().into());
                }
                // A hidden top-level tool window also receives TaskbarCreated.
                let hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    CLASS_NAME,
                    w!("Auto Flask tray"),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    null_mut(),
                    null_mut(),
                    instance,
                    null(),
                );
                if hwnd.is_null() {
                    let error = io::Error::last_os_error();
                    DestroyIcon(icon);
                    return Err(error.into());
                }
                let tray = Self {
                    hwnd,
                    state: Box::new(State {
                        icon,
                        taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
                        menu,
                        activate,
                    }),
                };
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&*tray.state as *const State) as isize);
                if Shell_NotifyIconW(NIM_ADD, &tray.state.notification(hwnd)) == 0 {
                    return Err(
                        io::Error::other("Could not register the Auto Flask tray icon").into(),
                    );
                }
                Ok(tray)
            }
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            // SAFETY: Drop runs on the UI thread before releasing the boxed
            // callback state and the icon resource.
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &self.state.notification(self.hwnd));
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                DestroyWindow(self.hwnd);
                DestroyIcon(self.state.icon);
            }
        }
    }

    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe {
            let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
            let Some(state) = state.as_ref() else {
                return DefWindowProcW(hwnd, message, wparam, lparam);
            };
            if message == TRAY_MESSAGE {
                match lparam as u32 & 0xffff {
                    WM_LBUTTONUP | NIN_KEYSELECT => {
                        (state.activate)(Action::Open);
                        let _ = state.menu.hide();
                    }
                    WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(&state.menu),
                    _ => {}
                }
                return 0;
            }
            if message != 0 && message == state.taskbar_created {
                Shell_NotifyIconW(NIM_ADD, &state.notification(hwnd));
                return 0;
            }
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
    }

    fn create_menu(activate: Rc<dyn Fn(Action)>) -> Result<TrayMenu, slint::PlatformError> {
        let menu = TrayMenu::new()?;
        let weak = menu.as_weak();
        menu.on_chosen(move |index| {
            if let Some(&action) = ACTIONS.get(index as usize) {
                // Transfer focus while the user-activated popup still owns it.
                activate(action);
                if let Some(menu) = weak.upgrade() {
                    let _ = menu.hide();
                }
            }
        });
        let weak = menu.as_weak();
        menu.on_dismiss(move || {
            if let Some(menu) = weak.upgrade() {
                let _ = menu.hide();
            }
        });
        let weak = menu.as_weak();
        menu.window().on_winit_window_event(move |_, event| {
            if matches!(event, WindowEvent::Focused(false)) {
                let weak = weak.clone();
                // Let Winit finish processing the focus change before hiding.
                let _ = slint::spawn_local(async move {
                    if let Some(menu) = weak.upgrade() {
                        if menu
                            .window()
                            .with_winit_window(|native| !native.has_focus())
                            == Some(true)
                        {
                            let _ = menu.hide();
                        }
                    }
                });
            }
            EventResult::Propagate
        });
        Ok(menu)
    }

    fn show_menu(menu: &TrayMenu) {
        let mut cursor = POINT::default();
        // SAFETY: Win32 fills the physical desktop coordinates.
        if unsafe { GetCursorPos(&mut cursor) } == 0 {
            return;
        }
        let window = menu.window();
        window.set_position(PhysicalPosition::new(cursor.x, cursor.y));
        let Some(size) = window.with_winit_window(|native| native.outer_size()) else {
            return;
        };
        let Some(hwnd) = desktop::native_handle(window) else {
            return;
        };

        let width = size.width as i32;
        let height = size.height as i32;
        let diameter = (menu.get_corner_fraction() * width as f32).round() as i32;
        // SAFETY: The window belongs to this UI thread, and a successful
        // SetWindowRgn transfers ownership of the region to Windows.
        unsafe {
            let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, diameter, diameter);
            if !region.is_null() && SetWindowRgn(hwnd, region, 0) == 0 {
                DeleteObject(region);
            }

            let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(monitor, &mut info) != 0 {
                let work = info.rcWork;
                let gap = (diameter / 2).max(4);
                let x = cursor
                    .x
                    .clamp(work.left, (work.right - width).max(work.left));
                let above = cursor.y - height - gap;
                let y = if above >= work.top {
                    above
                } else {
                    cursor.y + gap
                };
                let y = y.clamp(work.top, (work.bottom - height).max(work.top));
                window.set_position(PhysicalPosition::new(x, y));
            }
        }
        let _ = desktop::prepare_popup(window);
        if menu.show().is_ok() {
            menu.invoke_prepare();
            desktop::activate_window(window);
        }
    }
}
