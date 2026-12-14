//! Input-rule names are independent of the restricted game binding parsers.
use std::io;

use super::{key_label, KeyBinding, KeyModifier};

const KEYS: &[(u16, &str)] = &[
    (0x01, "Left Click"),
    (0x02, "Right Click"),
    (0x04, "Middle Click"),
    (0x05, "Mouse 4"),
    (0x06, "Mouse 5"),
    (0x08, "Backspace"),
    (0x09, "Tab"),
    (0x0D, "Enter"),
    (0x10, "Shift"),
    (0x11, "Ctrl"),
    (0x12, "Alt"),
    (0x13, "Pause"),
    (0x14, "Caps Lock"),
    (0x1B, "Esc"),
    (0x20, "Space"),
    (0x21, "PageUp"),
    (0x22, "PageDown"),
    (0x23, "End"),
    (0x24, "Home"),
    (0x25, "Left"),
    (0x26, "Up"),
    (0x27, "Right"),
    (0x28, "Down"),
    (0x2C, "Print Screen"),
    (0x2D, "Insert"),
    (0x2E, "Delete"),
    (0x5B, "Left Win"),
    (0x5C, "Right Win"),
    (0x5D, "Menu"),
    (0x6A, "Numpad Multiply"),
    (0x6B, "Numpad Add"),
    (0x6D, "Numpad Subtract"),
    (0x6E, "Numpad Decimal"),
    (0x6F, "Numpad Divide"),
    (0x90, "Num Lock"),
    (0x91, "Scroll Lock"),
    (0xA0, "Left Shift"),
    (0xA1, "Right Shift"),
    (0xA2, "Left Ctrl"),
    (0xA3, "Right Ctrl"),
    (0xA4, "Left Alt"),
    (0xA5, "Right Alt"),
    (0xBA, "Semicolon"),
    (0xBB, "Plus"),
    (0xBC, "Comma"),
    (0xBD, "Minus"),
    (0xBE, "Period"),
    (0xBF, "Slash"),
    (0xC0, "Backtick"),
    (0xDB, "Left Bracket"),
    (0xDC, "Backslash"),
    (0xDD, "Right Bracket"),
    (0xDE, "Quote"),
    (0xE2, "OEM 102"),
];

pub(super) fn key_name(vk: u16) -> Option<&'static str> {
    KEYS.iter()
        .find_map(|&(code, name)| (vk == code).then_some(name))
}

fn code(name: &str) -> Option<u16> {
    let name = match name {
        "CONTROL" => "CTRL",
        "ESCAPE" => "ESC",
        "SPACEBAR" => "SPACE",
        "MOUSE4" | "BACK BUTTON" => "MOUSE 4",
        "MOUSE5" | "FORWARD BUTTON" => "MOUSE 5",
        ";" => "SEMICOLON",
        "=" => "PLUS",
        "," => "COMMA",
        "-" => "MINUS",
        "." => "PERIOD",
        "/" => "SLASH",
        "`" => "BACKTICK",
        "[" => "LEFT BRACKET",
        "]" => "RIGHT BRACKET",
        "\\" => "BACKSLASH",
        "'" => "QUOTE",
        _ => name,
    };
    if let Some(&(code, _)) = KEYS.iter().find(|(_, key)| key.eq_ignore_ascii_case(name)) {
        return Some(code);
    }
    if let Some(number) = name
        .strip_prefix("NUMPAD ")
        .or_else(|| name.strip_prefix("NUMPAD"))
    {
        let number = number.parse::<u16>().ok()?;
        return (number <= 9).then_some(0x60 + number);
    }
    if let Some(number) = name.strip_prefix('F').filter(|number| !number.is_empty()) {
        let number = number.parse::<u16>().ok()?;
        return (1..=24).contains(&number).then_some(0x6F + number);
    }
    super::named_key_code(name)
}

pub(super) fn modifier_mask(modifier: KeyModifier) -> u8 {
    match modifier {
        KeyModifier::None => 0,
        KeyModifier::Control => 1,
        KeyModifier::Shift => 2,
        KeyModifier::Alt => 4,
        KeyModifier::Chord(mask) => mask,
    }
}

pub(super) fn modifiers(binding: KeyBinding) -> impl DoubleEndedIterator<Item = u16> {
    let mask = modifier_mask(binding.modifier);
    [(1, 0x11), (2, 0x10), (4, 0x12), (8, 0x5B)]
        .into_iter()
        .filter_map(move |(bit, vk)| (mask & bit != 0).then_some(vk))
}

pub(super) fn binding_label(binding: KeyBinding) -> String {
    let mut parts: Vec<_> = modifiers(binding)
        .map(|vk| {
            if vk == 0x5B {
                "Win".into()
            } else {
                key_label(vk)
            }
        })
        .collect();
    let key = if (0x60..=0x69).contains(&binding.vk) {
        format!("Numpad {}", binding.vk - 0x60)
    } else {
        key_label(binding.vk)
    };
    parts.push(key);
    parts.join("+")
}

impl KeyBinding {
    pub fn requires_control(self) -> bool {
        modifier_mask(self.modifier) & 1 != 0 || matches!(self.vk, 0x11 | 0xA2 | 0xA3)
    }
    /// The broad input-rule parser does not alter PoE's modifier encoding.
    pub fn parse_input(value: &str) -> io::Result<Self> {
        let upper = value.trim().to_ascii_uppercase();
        let mut parts = upper.split('+').map(str::trim).peekable();
        let mut mask = 0;
        let mut vk = None;
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                vk = code(part);
            } else {
                let bit = match part {
                    "CTRL" | "CONTROL" => 1,
                    "SHIFT" => 2,
                    "ALT" => 4,
                    "WIN" => 8,
                    _ => 0,
                };
                if bit == 0 || mask & bit != 0 {
                    return Err(invalid());
                }
                mask |= bit;
            }
        }
        let vk = vk.ok_or_else(invalid)?;
        if matches!((mask, vk), (mask, 0x10 | 0xA0 | 0xA1) if mask & 2 != 0)
            || matches!(vk, 0x11 | 0xA2 | 0xA3) && mask & 1 != 0
            || matches!(vk, 0x12 | 0xA4 | 0xA5) && mask & 4 != 0
            || matches!(vk, 0x5B | 0x5C) && mask & 8 != 0
        {
            return Err(invalid());
        }
        let modifier = match mask {
            0 => KeyModifier::None,
            1 => KeyModifier::Control,
            2 => KeyModifier::Shift,
            4 => KeyModifier::Alt,
            _ => KeyModifier::Chord(mask),
        };
        Ok(Self { vk, modifier })
    }

    pub fn input_names() -> Vec<String> {
        let mut names: Vec<_> = (b'A'..=b'Z')
            .chain(b'0'..=b'9')
            .map(|key| char::from(key).to_string())
            .collect();
        names.extend((1..=24).map(|key| format!("F{key}")));
        names.extend((0..=9).map(|key| format!("Numpad {key}")));
        names.extend(KEYS.iter().map(|(_, name)| (*name).to_owned()));
        names
    }
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "Choose a valid key or mouse button",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_names_and_chords_round_trip() {
        for name in KeyBinding::input_names() {
            let key = KeyBinding::parse_input(&name).unwrap();
            assert_eq!(key.label(), name);
        }
        for name in [
            "Ctrl+Shift+Q",
            "Alt+Mouse 4",
            "Win+F24",
            "Right Ctrl",
            "Numpad 9",
        ] {
            let key = KeyBinding::parse_input(name).unwrap();
            assert_eq!(key.label(), name);
        }
        for name in [
            "",
            "Ctrl+",
            "Ctrl+Ctrl+Q",
            "Unknown",
            "Ctrl+Ctrl",
            "Shift+Left Shift",
        ] {
            assert!(KeyBinding::parse_input(name).is_err(), "{name}");
        }
        assert_eq!(
            KeyBinding::parse_input("Ctrl+Q").unwrap(),
            KeyBinding::for_skill(81, 2).unwrap()
        );
    }
}
