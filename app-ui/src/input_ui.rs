//! Broad rule-input recording; preset/game binding capture remains unchanged.
use poe2_auto_flask::input::KeyBinding;
use slint::winit_030::winit;
use slint::{ComponentHandle, SharedString};
use winit::keyboard::{KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

use crate::{AppWindow, FieldInputState};

pub(super) fn format_binding(
    text: SharedString,
    shift: bool,
    control: bool,
    alt: bool,
    meta: bool,
) -> SharedString {
    use slint::platform::Key;
    let mut name = text.to_string();
    if text == " " {
        name = "Space".into();
    } else if let Some(character) = text.chars().next().filter(|_| text.chars().count() == 1) {
        for (key, label) in [
            (Key::Backspace, "Backspace"),
            (Key::Tab, "Tab"),
            (Key::Return, "Enter"),
            (Key::Escape, "Esc"),
            (Key::Delete, "Delete"),
            (Key::Insert, "Insert"),
            (Key::Home, "Home"),
            (Key::End, "End"),
            (Key::PageUp, "PageUp"),
            (Key::PageDown, "PageDown"),
            (Key::LeftArrow, "Left"),
            (Key::RightArrow, "Right"),
            (Key::UpArrow, "Up"),
            (Key::DownArrow, "Down"),
        ] {
            if char::from(key) == character {
                name = label.into();
            }
        }
        if (char::from(Key::F1)..=char::from(Key::F24)).contains(&character) {
            name = format!(
                "F{}",
                u32::from(character) - u32::from(char::from(Key::F1)) + 1
            );
        }
    }
    chord(&name, shift, control, alt, meta)
        .unwrap_or_default()
        .into()
}

fn chord(key: &str, shift: bool, control: bool, alt: bool, meta: bool) -> Option<String> {
    let mut text = String::new();
    for (enabled, prefix) in [
        (control, "Ctrl+"),
        (shift, "Shift+"),
        (alt, "Alt+"),
        (meta, "Win+"),
    ] {
        if enabled {
            text.push_str(prefix);
        }
    }
    text.push_str(key);
    KeyBinding::parse_input(&text).ok().map(KeyBinding::label)
}

#[derive(Default)]
pub(super) struct Recorder {
    modifier: Option<(PhysicalKey, &'static str)>,
}

impl Recorder {
    pub fn handle(
        &mut self,
        ui: &AppWindow,
        event: &winit::event::KeyEvent,
        modifiers: ModifiersState,
    ) -> bool {
        let fields = ui.global::<FieldInputState>();
        if !fields.get_input_focused() {
            self.modifier = None;
            return false;
        }
        let modifier = match event.physical_key {
            PhysicalKey::Code(code) => match code {
                KeyCode::ControlLeft => Some("Left Ctrl"),
                KeyCode::ControlRight => Some("Right Ctrl"),
                KeyCode::ShiftLeft => Some("Left Shift"),
                KeyCode::ShiftRight => Some("Right Shift"),
                KeyCode::AltLeft => Some("Left Alt"),
                KeyCode::AltRight => Some("Right Alt"),
                KeyCode::SuperLeft => Some("Left Win"),
                KeyCode::SuperRight => Some("Right Win"),
                _ => None,
            },
            _ => None,
        };
        if let Some(name) = modifier {
            if event.state.is_pressed() {
                self.modifier = Some((event.physical_key, name));
            } else if self
                .modifier
                .is_some_and(|(key, _)| key == event.physical_key)
            {
                self.modifier = None;
                publish(ui, name.into());
            }
            return true;
        }
        if !event.state.is_pressed() {
            return true;
        }
        self.modifier = None;
        // Escape cancels recording. It remains selectable from the key list.
        if event.logical_key == NamedKey::Escape {
            return false;
        }
        let name = key_name(event);
        if let Some(value) = name.and_then(|name| {
            chord(
                &name,
                modifiers.shift_key(),
                modifiers.control_key(),
                modifiers.alt_key(),
                modifiers.super_key(),
            )
        }) {
            publish(ui, value);
        }
        true
    }
}

fn publish(ui: &AppWindow, value: String) {
    let fields = ui.global::<FieldInputState>();
    fields.set_recorded_input(value.into());
    fields.set_input_revision(fields.get_input_revision().wrapping_add(1));
}

fn key_name(event: &winit::event::KeyEvent) -> Option<String> {
    if let PhysicalKey::Code(code) = event.physical_key {
        let name = match code {
            KeyCode::Numpad0 => Some("Numpad 0"),
            KeyCode::Numpad1 => Some("Numpad 1"),
            KeyCode::Numpad2 => Some("Numpad 2"),
            KeyCode::Numpad3 => Some("Numpad 3"),
            KeyCode::Numpad4 => Some("Numpad 4"),
            KeyCode::Numpad5 => Some("Numpad 5"),
            KeyCode::Numpad6 => Some("Numpad 6"),
            KeyCode::Numpad7 => Some("Numpad 7"),
            KeyCode::Numpad8 => Some("Numpad 8"),
            KeyCode::Numpad9 => Some("Numpad 9"),
            KeyCode::NumpadAdd => Some("Numpad Add"),
            KeyCode::NumpadSubtract => Some("Numpad Subtract"),
            KeyCode::NumpadMultiply => Some("Numpad Multiply"),
            KeyCode::NumpadDivide => Some("Numpad Divide"),
            KeyCode::NumpadDecimal => Some("Numpad Decimal"),
            KeyCode::NumpadEnter => Some("Enter"),
            _ => None,
        };
        if let Some(name) = name {
            return Some(name.into());
        }
    }
    match event.key_without_modifiers() {
        winit::keyboard::Key::Character(value) => Some(if value == " " {
            "Space".into()
        } else {
            value.to_string()
        }),
        winit::keyboard::Key::Named(key) => Some(match key {
            NamedKey::ArrowLeft => "Left".into(),
            NamedKey::ArrowRight => "Right".into(),
            NamedKey::ArrowUp => "Up".into(),
            NamedKey::ArrowDown => "Down".into(),
            NamedKey::CapsLock => "Caps Lock".into(),
            NamedKey::NumLock => "Num Lock".into(),
            NamedKey::ScrollLock => "Scroll Lock".into(),
            NamedKey::PrintScreen => "Print Screen".into(),
            NamedKey::ContextMenu => "Menu".into(),
            other => format!("{other:?}"),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn broad_recording_formats_chords_buttons_and_navigation() {
        for (text, expected) in [
            ("Mouse 5", "Ctrl+Shift+Mouse 5"),
            ("Numpad 2", "Ctrl+Shift+Numpad 2"),
            (";", "Ctrl+Shift+Semicolon"),
        ] {
            assert_eq!(
                format_binding(text.into(), true, true, false, false),
                expected
            );
        }
        assert_eq!(
            format_binding(
                slint::platform::Key::Home.into(),
                false,
                false,
                false,
                false
            ),
            "Home"
        );
        assert_eq!(
            format_binding(" ".into(), false, false, false, false),
            "Space"
        );
    }
}
