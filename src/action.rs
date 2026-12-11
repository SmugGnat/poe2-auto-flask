//! Shared, allocation-free action dispatch. A policy chooses the action,
//! provides its game-specific final validation, and owns all cooldown/rotation
//! bookkeeping. Only a successful SendInput returns a sent timestamp.
//!
//! Dispatch performs no game-memory reads itself. The validation callback
//! can request only the state required by the selected game's policy.
use std::io;
use std::time::Instant;

use crate::input::{control_is_down, is_process_foreground, send_key, KeyBinding};
use crate::process::Process;

/// Maximum number of flask slots any supported game can request.
const MAX_FLASK_SLOTS: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    Flask { slot: usize },
    Skill,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionRequest {
    pub kind: ActionKind,
    pub binding: KeyBinding,
}

impl ActionRequest {
    pub fn flask(slot: usize, binding: KeyBinding) -> Self {
        Self {
            kind: ActionKind::Flask { slot },
            binding,
        }
    }

    pub fn skill(binding: KeyBinding) -> Self {
        Self {
            kind: ActionKind::Skill,
            binding,
        }
    }
}

#[derive(Debug)]
pub enum Dispatch<T> {
    Skipped,
    Sent { validated: T, sent_at: Instant },
}

#[derive(Debug)]
pub enum DispatchError {
    /// A game-specific memory or safety read became invalid before input.
    Validation(io::Error),
    /// The underlying input operation failed, or the request was malformed.
    Input(io::Error),
}

impl DispatchError {
    pub fn into_io(self) -> io::Error {
        match self {
            Self::Validation(error) | Self::Input(error) => error,
        }
    }
}

/// Recheck focus, Ctrl and the mouse target across policy validation. A read
/// can finish after the user moves the pointer or starts a price check.
/// The policy decides whether to re-sample memory, effects or chat.
pub fn dispatch<T>(
    process: &Process,
    action: ActionRequest,
    validate: impl FnOnce() -> io::Result<Option<T>>,
) -> Result<Dispatch<T>, DispatchError> {
    dispatch_with(
        action,
        || {
            is_process_foreground(process.pid())
                && !control_is_down()
                && action.binding.pointer_allows(process.pid())
        },
        validate,
        send_key,
    )
}

fn dispatch_with<T>(
    action: ActionRequest,
    input_allowed: impl Fn() -> bool,
    validate: impl FnOnce() -> io::Result<Option<T>>,
    send: impl FnOnce(KeyBinding) -> io::Result<()>,
) -> Result<Dispatch<T>, DispatchError> {
    match action.kind {
        ActionKind::Flask { slot } if slot < MAX_FLASK_SLOTS => {}
        ActionKind::Skill => {}
        ActionKind::Flask { .. } => {
            return Err(DispatchError::Input(io::Error::new(
                io::ErrorKind::InvalidInput,
                "flask action slot is outside the supported range",
            )));
        }
    }
    if !input_allowed() {
        return Ok(Dispatch::Skipped);
    }
    let Some(validated) = validate().map_err(DispatchError::Validation)? else {
        return Ok(Dispatch::Skipped);
    };
    if !input_allowed() {
        return Ok(Dispatch::Skipped);
    }
    send(action.binding).map_err(DispatchError::Input)?;
    Ok(Dispatch::Sent {
        validated,
        sent_at: Instant::now(),
    })
}

#[cfg(test)]
mod tests;
