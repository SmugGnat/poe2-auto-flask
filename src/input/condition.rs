//! Persisted input conditions shared by both games.
use std::io;

use serde::{Deserialize, Serialize};

use super::KeyBinding;

pub const MAX_DURATION_MS: u32 = 300_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputMode {
    #[default]
    Down,
    Up,
    Held,
    Pressed,
    Released,
}

impl InputMode {
    pub const ALL: [Self; 5] = [
        Self::Down,
        Self::Up,
        Self::Held,
        Self::Pressed,
        Self::Released,
    ];
    pub const LABELS: [&'static str; 5] = ["Down", "Up", "Held", "Pressed", "Released"];

    pub fn uses_duration(self) -> bool {
        matches!(self, Self::Held | Self::Pressed)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InputCondition {
    pub key: String,
    pub mode: InputMode,
    pub duration_ms: u32,
}

impl InputCondition {
    pub fn validate(&self) -> io::Result<()> {
        KeyBinding::parse_input(&self.key)?;
        if self.duration_ms > MAX_DURATION_MS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Use an input duration from 0 to 300000 ms",
            ));
        }
        if !self.mode.uses_duration() && self.duration_ms != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "This input state does not use a duration",
            ));
        }
        Ok(())
    }

    pub fn label(&self) -> String {
        let key = KeyBinding::parse_input(&self.key)
            .map_or_else(|_| "Choose Input".into(), KeyBinding::label);
        let state = match self.mode {
            InputMode::Held => format!("Held ≥ {} ms", self.duration_ms),
            InputMode::Pressed if self.duration_ms > 0 => {
                format!("Pressed Within {} ms", self.duration_ms)
            }
            mode => InputMode::LABELS[InputMode::ALL
                .iter()
                .position(|item| *item == mode)
                .unwrap()]
            .into(),
        };
        format!("Input · {key} · {state}")
    }
}
