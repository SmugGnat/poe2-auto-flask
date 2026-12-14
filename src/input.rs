use std::io;
use std::mem::size_of;

use windows_sys::Win32::Foundation::HWND;
#[cfg(windows)]
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYEVENTF_KEYUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEINPUT, VK_CONTROL, VK_F11, VK_MBUTTON, VK_MENU, VK_RBUTTON, VK_SHIFT,
};

pub mod condition;
#[cfg(windows)]
pub(crate) mod held;
mod keys;
#[cfg(windows)]
pub mod monitor;

/// Identifies this application's output without excluding keyboard remappers.
const INPUT_TAG: usize = 0x50414649;
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, WindowFromPoint};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct KeyBinding {
    pub vk: u16,
    pub modifier: KeyModifier,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum KeyModifier {
    None,
    Shift,
    Control,
    Alt,
    /// Input conditions/actions support chords independently of PoE's encoding.
    Chord(u8),
}

impl KeyBinding {
    #[cfg(test)]
    pub const fn new(vk: u16, modifier: KeyModifier) -> Self {
        Self { vk, modifier }
    }

    pub fn from_poe(vk: u16, modifier: u8) -> io::Result<Self> {
        if vk == 0 || vk > 0xFF {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("virtual-key code {vk} is outside the Win32 range"),
            ));
        }

        // PoE2 may encode mouse-button bindings as virtual-key values. Their config encoding is
        // not currently supported, so fail closed instead of treating a mouse button as a key.
        if matches!(vk, 0x01 | 0x02 | 0x04 | 0x05 | 0x06) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "mouse-button flask bindings are not supported yet",
            ));
        }

        Self::with_modifier(vk, modifier)
    }

    pub(crate) fn for_skill(vk: u16, modifier: u8) -> io::Result<Self> {
        if matches!(vk, VK_RBUTTON | VK_MBUTTON) {
            Self::with_modifier(vk, modifier)
        } else {
            Self::from_poe(vk, modifier)
        }
    }

    fn with_modifier(vk: u16, modifier: u8) -> io::Result<Self> {
        let modifier = match modifier {
            0 => KeyModifier::None,
            1 => KeyModifier::Shift,
            2 => KeyModifier::Control,
            3 => KeyModifier::Alt,
            value => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unknown PoE2 modifier value {value}"),
                ));
            }
        };
        Ok(Self { vk, modifier })
    }

    /// Mouse input hits the window under the cursor. Verify its owner and
    /// leave a physically held button alone.
    #[cfg(windows)]
    pub(crate) fn pointer_allows(self, pid: u32) -> bool {
        (mouse_flags(self.vk).is_none() || !key_is_down(self.vk)) && self.pointer_targets(pid)
    }

    #[cfg(windows)]
    pub(crate) fn pointer_targets(self, pid: u32) -> bool {
        if mouse_flags(self.vk).is_none() {
            return true;
        }
        let mut point = POINT { x: 0, y: 0 };
        (unsafe { GetCursorPos(&mut point) != 0 })
            && window_belongs_to(unsafe { WindowFromPoint(point) }, pid)
    }

    pub fn label(self) -> String {
        keys::binding_label(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct AutomationKey(u16);

impl Default for AutomationKey {
    fn default() -> Self {
        Self(VK_F11)
    }
}

impl AutomationKey {
    pub fn parse(key: &str) -> io::Result<Self> {
        named_key_code(key.trim()).map(Self).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Choose a letter, digit, or function key from F1 to F12.",
            )
        })
    }

    pub fn label(self) -> String {
        key_label(self.0)
    }

    pub fn conflicts_with(self, binding: KeyBinding) -> bool {
        self.0 == binding.vk
    }

    pub fn is_down(self) -> bool {
        key_is_down(self.0)
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

fn key_is_down(vk: u16) -> bool {
    unsafe { GetAsyncKeyState(i32::from(vk)) < 0 }
}

/// The Win32 Ctrl state includes either side of the keyboard.
#[cfg(windows)]
pub(crate) fn control_is_down() -> bool {
    key_is_down(VK_CONTROL)
}

impl TryFrom<String> for AutomationKey {
    type Error = io::Error;

    fn try_from(value: String) -> io::Result<Self> {
        Self::parse(&value)
    }
}

impl From<AutomationKey> for String {
    fn from(value: AutomationKey) -> Self {
        value.label()
    }
}

pub fn named_key_code(key: &str) -> Option<u16> {
    match key.as_bytes() {
        [byte] if byte.is_ascii_alphanumeric() => Some(u16::from(byte.to_ascii_uppercase())),
        [b'F' | b'f', ..] => {
            let number = key[1..].parse::<u16>().ok()?;
            (1..=12).contains(&number).then(|| 0x6F + number)
        }
        _ => None,
    }
}

pub(crate) fn named_skill_key_code(key: &str) -> Option<u16> {
    match key {
        "RIGHT CLICK" => Some(VK_RBUTTON),
        "MIDDLE CLICK" => Some(VK_MBUTTON),
        _ => named_key_code(key),
    }
}

pub fn is_process_foreground(pid: u32) -> bool {
    window_belongs_to(unsafe { GetForegroundWindow() }, pid)
}

fn window_belongs_to(hwnd: HWND, pid: u32) -> bool {
    if hwnd.is_null() {
        return false;
    }

    let mut window_pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut window_pid);
    }
    window_pid == pid
}

pub fn send_key(binding: KeyBinding) -> io::Result<()> {
    if let Some(modifier_vk) = modifier_vk(binding.modifier) {
        let inputs = [
            keyboard_input(modifier_vk, false),
            binding_input(binding.vk, false),
            binding_input(binding.vk, true),
            keyboard_input(modifier_vk, true),
        ];
        send_inputs(&inputs)
    } else {
        let inputs = [
            binding_input(binding.vk, false),
            binding_input(binding.vk, true),
        ];
        send_inputs(&inputs)
    }
}

/// Generic input taps leave already held modifiers owned by the user.
#[cfg(windows)]
pub(crate) fn send_input(binding: KeyBinding) -> io::Result<()> {
    let modifiers: Vec<_> = keys::modifiers(binding)
        .filter(|&vk| !key_is_down(vk))
        .collect();
    let mut inputs = Vec::with_capacity(10);
    for &vk in &modifiers {
        inputs.push(keyboard_input(vk, false));
    }
    for release in [false, true] {
        let mut event = binding_input(binding.vk, release);
        if mouse_flags(binding.vk).is_none()
            && matches!(binding.vk, 0x21..=0x2E | 0x5B..=0x5D | 0x6F | 0x90 | 0xA3 | 0xA5)
        {
            unsafe {
                event.Anonymous.ki.dwFlags |=
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::KEYEVENTF_EXTENDEDKEY;
            }
        }
        inputs.push(event);
    }
    for &vk in modifiers.iter().rev() {
        inputs.push(keyboard_input(vk, true));
    }
    send_inputs(&inputs)
}

#[cfg(windows)]
pub(crate) fn input_available(binding: KeyBinding) -> bool {
    !key_is_down(binding.vk)
}

fn modifier_vk(modifier: KeyModifier) -> Option<u16> {
    match modifier {
        KeyModifier::None => None,
        KeyModifier::Shift => Some(VK_SHIFT),
        KeyModifier::Control => Some(VK_CONTROL),
        KeyModifier::Alt => Some(VK_MENU),
        KeyModifier::Chord(_) => None,
    }
}

fn send_inputs(inputs: &[INPUT]) -> io::Result<()> {
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            size_of::<INPUT>() as i32,
        )
    };
    if sent != inputs.len() as u32 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn mouse_flags(vk: u16) -> Option<(u32, u32)> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP,
    };
    match vk {
        0x01 => Some((MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP)),
        VK_RBUTTON => Some((MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP)),
        VK_MBUTTON => Some((MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP)),
        0x05 | 0x06 => Some((MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP)),
        _ => None,
    }
}

fn binding_input(vk: u16, release: bool) -> INPUT {
    let Some((down, up)) = mouse_flags(vk) else {
        return keyboard_input(vk, release);
    };
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: if release { up } else { down },
                mouseData: match vk {
                    0x05 => 1,
                    0x06 => 2,
                    _ => 0,
                },
                dwExtraInfo: INPUT_TAG,
                ..Default::default()
            },
        },
    }
}

fn keyboard_input(vk: u16, key_up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if key_up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: INPUT_TAG,
            },
        },
    }
}

fn key_label(vk: u16) -> String {
    if let Some(name) = keys::key_name(vk) {
        return name.to_owned();
    }
    if (b'0' as u16..=b'9' as u16).contains(&vk) || (b'A' as u16..=b'Z' as u16).contains(&vk) {
        return char::from_u32(vk as u32).unwrap_or('?').to_string();
    }
    if (0x70..=0x87).contains(&vk) {
        return format!("F{}", vk - 0x6F);
    }

    match vk {
        VK_RBUTTON => "Right Click".to_string(),
        VK_MBUTTON => "Middle Click".to_string(),
        0x08 => "Backspace".to_string(),
        0x09 => "Tab".to_string(),
        0x0D => "Enter".to_string(),
        0x1B => "Esc".to_string(),
        0x20 => "Space".to_string(),
        0x21 => "PageUp".to_string(),
        0x22 => "PageDown".to_string(),
        0x23 => "End".to_string(),
        0x24 => "Home".to_string(),
        0x25 => "Left".to_string(),
        0x26 => "Up".to_string(),
        0x27 => "Right".to_string(),
        0x28 => "Down".to_string(),
        0x2D => "Insert".to_string(),
        0x2E => "Delete".to_string(),
        _ => format!("VK_0x{vk:02X}"),
    }
}

#[cfg(test)]
mod tests {
    use super::{KeyBinding, KeyModifier};

    #[test]
    fn poe_modifier_values_map_to_supported_modifiers() {
        assert_eq!(
            KeyBinding::from_poe(81, 0).unwrap().modifier,
            KeyModifier::None
        );
        assert_eq!(
            KeyBinding::from_poe(81, 1).unwrap().modifier,
            KeyModifier::Shift
        );
        assert_eq!(
            KeyBinding::from_poe(81, 2).unwrap().modifier,
            KeyModifier::Control
        );
        assert_eq!(
            KeyBinding::from_poe(81, 3).unwrap().modifier,
            KeyModifier::Alt
        );
        assert!(KeyBinding::from_poe(81, 4).is_err());
    }

    #[test]
    fn skill_mouse_bindings_use_mouse_events_and_keep_other_bindings_keyboard_only() {
        use super::*;
        use crate::poe1::config::skill_binding;

        for (name, vk, down, up) in [
            (
                "Right Click",
                VK_RBUTTON,
                MOUSEEVENTF_RIGHTDOWN,
                MOUSEEVENTF_RIGHTUP,
            ),
            (
                "Middle Click",
                VK_MBUTTON,
                MOUSEEVENTF_MIDDLEDOWN,
                MOUSEEVENTF_MIDDLEUP,
            ),
        ] {
            let chord = format!("Ctrl+{name}");
            let binding = skill_binding(&chord, "test").unwrap();
            assert_eq!(binding.vk, vk);
            assert_eq!(binding.modifier, KeyModifier::Control);
            assert_eq!(binding.label(), chord);
            assert!(AutomationKey::parse(name).is_err());
            assert!(KeyBinding::from_poe(vk, 0).is_err());
            for (released, expected) in [(false, down), (true, up)] {
                let event = binding_input(binding.vk, released);
                assert_eq!(event.r#type, INPUT_MOUSE);
                let mouse = unsafe { event.Anonymous.mi };
                assert_eq!(mouse.dwFlags, expected);
                assert_eq!((mouse.dx, mouse.dy, mouse.mouseData), (0, 0, 0));
            }
        }
        assert!(skill_binding("Left Click", "test").is_err());
        assert!(skill_binding("Mouse 4", "test").is_err());
        assert_eq!(binding_input(b'Q' as u16, false).r#type, INPUT_KEYBOARD);
    }

    #[test]
    fn binding_labels_are_readable() {
        assert_eq!(KeyBinding::new(81, KeyModifier::None).label(), "Q");
        assert_eq!(KeyBinding::new(81, KeyModifier::Shift).label(), "Shift+Q");
        assert_eq!(
            KeyBinding::new(0x70, KeyModifier::Control).label(),
            "Ctrl+F1"
        );
    }

    #[test]
    fn all_automated_output_is_tagged_and_side_buttons_use_mouse_events() {
        use super::*;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP};
        for vk in [1, 2, 4, 5, 6] {
            for release in [false, true] {
                let event = binding_input(vk, release);
                assert_eq!(event.r#type, INPUT_MOUSE);
                let mouse = unsafe { event.Anonymous.mi };
                assert_eq!(mouse.dwExtraInfo, INPUT_TAG);
                if matches!(vk, 5 | 6) {
                    assert_eq!(mouse.mouseData, u32::from(vk - 4));
                    assert_eq!(
                        mouse.dwFlags,
                        if release {
                            MOUSEEVENTF_XUP
                        } else {
                            MOUSEEVENTF_XDOWN
                        }
                    );
                }
            }
        }
        for release in [false, true] {
            assert_eq!(
                unsafe { keyboard_input(81, release).Anonymous.ki }.dwExtraInfo,
                INPUT_TAG
            );
        }
    }
}
