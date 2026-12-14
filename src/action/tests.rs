use std::cell::Cell;

use crate::input::KeyModifier;

use super::*;

fn key() -> KeyBinding {
    KeyBinding::new(b'1' as u16, KeyModifier::None)
}

#[test]
fn successful_dispatch_returns_context_and_send_timestamp() {
    let sends = Cell::new(0);
    let started = Instant::now();
    let result = dispatch_with(
        ActionRequest::flask(4, key()),
        || true,
        || Ok(Some(42u32)),
        |_| {
            sends.set(sends.get() + 1);
            Ok(())
        },
    )
    .unwrap();
    match result {
        Dispatch::Sent { validated, sent_at } => {
            assert_eq!(validated, 42);
            assert!(sent_at >= started);
        }
        Dispatch::Skipped => panic!("valid action was skipped"),
    }
    assert_eq!(sends.get(), 1);
}

#[test]
fn unfocused_game_never_runs_validation_or_sends() {
    let checks = Cell::new(0);
    let result = dispatch_with(
        ActionRequest::flask(0, key()),
        || false,
        || {
            checks.set(checks.get() + 1);
            Ok(Some(()))
        },
        |_| panic!("must not send when game is unfocused"),
    )
    .unwrap();
    assert!(matches!(result, Dispatch::Skipped));
    assert_eq!(checks.get(), 0);
}

#[test]
fn denied_policy_action_never_sends() {
    let result = dispatch_with(
        ActionRequest::flask(1, key()),
        || true,
        || Ok::<_, io::Error>(None::<()>),
        |_| panic!("must not send when policy denies"),
    )
    .unwrap();
    assert!(matches!(result, Dispatch::Skipped));
}

#[test]
fn losing_focus_during_validation_prevents_input() {
    let calls = Cell::new(0);
    let result = dispatch_with(
        ActionRequest::flask(0, key()),
        || {
            calls.set(calls.get() + 1);
            calls.get() == 1
        },
        || Ok(Some(())),
        |_| panic!("must not send after focus loss"),
    )
    .unwrap();
    assert!(matches!(result, Dispatch::Skipped));
    assert_eq!(calls.get(), 2);
}

#[test]
fn generic_input_obeys_the_same_dispatch_gates_and_validation() {
    let binding = KeyBinding::parse_input("Mouse 5").unwrap();
    for allowed in [false, true] {
        let result = dispatch_with(
            ActionRequest::input(binding),
            || allowed,
            || Ok(None::<()>),
            |_| panic!("denied input must not send"),
        )
        .unwrap();
        assert!(matches!(result, Dispatch::Skipped));
    }
    let checks = Cell::new(0);
    let result = dispatch_with(
        ActionRequest::input(binding),
        || {
            checks.set(checks.get() + 1);
            checks.get() == 1
        },
        || Ok(Some(())),
        |_| panic!("focus changed"),
    )
    .unwrap();
    assert!(matches!(result, Dispatch::Skipped));
    let result = dispatch_with(
        ActionRequest::input(binding),
        || true,
        || Ok(Some(())),
        |key| {
            assert_eq!(key, binding);
            Ok(())
        },
    )
    .unwrap();
    assert!(matches!(result, Dispatch::Sent { .. }));
}

#[test]
fn validation_failure_is_distinct_from_input_failure() {
    let result = dispatch_with(
        ActionRequest::flask(0, key()),
        || true,
        || Err::<Option<()>, _>(io::Error::new(io::ErrorKind::Interrupted, "stale state")),
        |_| panic!("must not send on validation error"),
    );
    assert!(matches!(result, Err(DispatchError::Validation(_))));

    let result = dispatch_with(
        ActionRequest::flask(0, key()),
        || true,
        || Ok(Some(())),
        |_| Err(io::Error::other("SendInput failed")),
    );
    assert!(matches!(result, Err(DispatchError::Input(_))));
}

#[test]
fn flask_and_skill_both_dispatch_without_consuming_the_other() {
    let sent = Cell::new(0);
    for action in [ActionRequest::flask(0, key()), ActionRequest::skill(key())] {
        let result = dispatch_with(
            action,
            || true,
            || Ok(Some(())),
            |_| {
                sent.set(sent.get() + 1);
                Ok(())
            },
        )
        .unwrap();
        assert!(matches!(result, Dispatch::Sent { .. }));
    }
    assert_eq!(sent.get(), 2);
    let mut called = false;
    let ignored = dispatch_with(
        ActionRequest::flask(0, key()),
        || true,
        || Ok::<_, io::Error>(None::<()>),
        |_| {
            called = true;
            Ok(())
        },
    )
    .unwrap();
    assert!(matches!(ignored, Dispatch::Skipped));
    assert!(!called);
    let permitted = dispatch_with(
        ActionRequest::skill(key()),
        || true,
        || Ok(Some(())),
        |_| {
            called = true;
            Ok(())
        },
    )
    .unwrap();
    assert!(matches!(permitted, Dispatch::Sent { .. }));
    assert!(called);
}

#[test]
fn two_independent_skills_and_a_flask_can_dispatch_in_one_decision_pass() {
    let sends = Cell::new(0);
    for action in [
        ActionRequest::flask(1, key()),
        ActionRequest::skill(KeyBinding::new(b'R' as u16, KeyModifier::None)),
        ActionRequest::skill(KeyBinding::new(b'T' as u16, KeyModifier::None)),
    ] {
        let result = dispatch_with(
            action,
            || true,
            || Ok(Some(())),
            |_| {
                sends.set(sends.get() + 1);
                Ok(())
            },
        )
        .unwrap();
        assert!(matches!(result, Dispatch::Sent { .. }));
    }
    assert_eq!(sends.get(), 3);
}

#[test]
fn malformed_flask_slot_never_runs_validation_or_sends() {
    let result: Result<Dispatch<()>, DispatchError> = dispatch_with(
        ActionRequest::flask(5, key()),
        || true,
        || panic!("invalid slot must not be validated"),
        |_| panic!("invalid slot must not send"),
    );
    assert!(matches!(result, Err(DispatchError::Input(_))));
}
