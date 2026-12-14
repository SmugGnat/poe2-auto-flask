use super::*;

fn condition(key: &str, mode: InputMode, duration_ms: u32) -> InputCondition {
    InputCondition {
        key: key.into(),
        mode,
        duration_ms,
    }
}

fn watch(keys: &[&str], now: Instant) -> Watch {
    let keys: Vec<_> = keys
        .iter()
        .map(|key| KeyBinding::parse_input(key).unwrap())
        .collect();
    let mut watch = Watch::new(10, &keys);
    watch.ready = true;
    watch.focus(true, now, |_| false);
    watch
}

#[test]
fn short_taps_survive_between_ticks_and_repeat_is_not_another_press() {
    let start = Instant::now();
    let mut watch = watch(&["Q"], start);
    watch.event(81, true, start);
    watch.event(81, true, start + Duration::from_millis(10));
    assert_eq!(watch.sequence, 1);
    watch.event(81, false, start + Duration::from_millis(20));
    let frame = watch.frame(0, start + Duration::from_millis(100)).unwrap();
    assert_eq!(
        frame.read(&condition("Q", InputMode::Pressed, 0)),
        Some(1.0)
    );
    assert_eq!(
        frame.read(&condition("Q", InputMode::Released, 0)),
        Some(1.0)
    );
    assert_eq!(frame.read(&condition("Q", InputMode::Down, 0)), Some(0.0));
    let next = watch
        .frame(frame.sequence, start + Duration::from_millis(200))
        .unwrap();
    assert_eq!(next.read(&condition("Q", InputMode::Pressed, 0)), Some(0.0));
    assert_eq!(
        next.read(&condition("Q", InputMode::Released, 0)),
        Some(0.0)
    );
    assert_eq!(
        next.read(&condition("Q", InputMode::Pressed, 500)),
        Some(1.0)
    );
    let expired = watch
        .frame(frame.sequence, start + Duration::from_millis(501))
        .unwrap();
    assert_eq!(
        expired.read(&condition("Q", InputMode::Pressed, 500)),
        Some(0.0)
    );
}

#[test]
fn held_is_continuous_and_releasing_clears_it() {
    let start = Instant::now();
    let mut watch = watch(&["Mouse 4"], start);
    watch.event(5, true, start);
    let held = condition("Mouse 4", InputMode::Held, 500);
    assert_eq!(
        watch
            .frame(0, start + Duration::from_millis(499))
            .unwrap()
            .read(&held),
        Some(0.0)
    );
    assert_eq!(
        watch
            .frame(0, start + Duration::from_millis(500))
            .unwrap()
            .read(&held),
        Some(1.0)
    );
    watch.event(5, false, start + Duration::from_millis(600));
    assert_eq!(
        watch
            .frame(0, start + Duration::from_millis(601))
            .unwrap()
            .read(&held),
        Some(0.0)
    );
    watch.event(5, true, start + Duration::from_millis(700));
    assert_eq!(
        watch
            .frame(0, start + Duration::from_millis(800))
            .unwrap()
            .read(&held),
        Some(0.0)
    );
}

#[test]
fn chords_and_generic_modifiers_accept_either_side() {
    let start = Instant::now();
    let mut watch = watch(&["Ctrl+Shift+Q", "Ctrl", "Right Ctrl"], start);
    watch.event(0xA3, true, start);
    watch.event(0xA0, true, start);
    watch.event(81, true, start);
    for key in ["Ctrl+Shift+Q", "Ctrl", "Right Ctrl"] {
        assert_eq!(
            watch
                .frame(0, start)
                .unwrap()
                .read(&condition(key, InputMode::Down, 0)),
            Some(1.0)
        );
    }
    watch.event(0xA0, false, start);
    assert_eq!(
        watch
            .frame(0, start)
            .unwrap()
            .read(&condition("Ctrl+Shift+Q", InputMode::Down, 0)),
        Some(0.0)
    );
}

#[test]
fn focus_changes_clear_history_without_fabricating_edges() {
    let start = Instant::now();
    let mut watch = watch(&["Q"], start);
    watch.event(81, true, start);
    let before = watch.frame(0, start).unwrap();
    watch.focus(false, start + Duration::from_millis(10), |_| false);
    assert!(watch.frame(0, start).is_none());
    watch.event(81, false, start);
    watch.focus(true, start + Duration::from_secs(1), |vk| vk == 81);
    let after = watch.frame(0, start + Duration::from_secs(1)).unwrap();
    assert_ne!(before.epoch, after.epoch);
    assert_eq!(after.read(&condition("Q", InputMode::Down, 0)), Some(1.0));
    assert_eq!(
        after.read(&condition("Q", InputMode::Pressed, 0)),
        Some(0.0)
    );
    assert_eq!(
        after.read(&condition("Q", InputMode::Pressed, 500)),
        Some(0.0)
    );
}

#[test]
fn unavailable_input_is_not_reported_as_up() {
    let start = Instant::now();
    let mut watch = Watch::new(10, &[KeyBinding::parse_input("Q").unwrap()]);
    watch.focus(true, start, |_| false);
    assert!(watch.frame(0, start).is_none());
    watch.ready = true;
    assert_eq!(
        watch
            .frame(0, start)
            .unwrap()
            .read(&condition("E", InputMode::Up, 0)),
        None
    );
}

#[test]
fn an_expired_edge_does_not_become_a_delayed_action() {
    let start = Instant::now();
    let mut watch = watch(&["Q"], start);
    watch.event(81, true, start);
    let late = watch.frame(0, start + Duration::from_millis(250)).unwrap();
    assert_eq!(late.read(&condition("Q", InputMode::Pressed, 0)), Some(0.0));
    assert_eq!(
        late.read(&condition("Q", InputMode::Pressed, 500)),
        Some(1.0)
    );
}

#[test]
fn a_new_event_cannot_replace_the_one_selected_by_preflight() {
    let start = Instant::now();
    let mut watch = watch(&["Q"], start);
    watch.event(81, true, start);
    let frame = watch.frame(0, start).unwrap();
    assert_eq!(
        frame.read(&condition("Q", InputMode::Pressed, 0)),
        Some(1.0)
    );
    watch.event(81, false, start);
    watch.event(81, true, start);
    let mut fresh = watch.frame(frame.since, start).unwrap();
    fresh.sequence = frame.sequence;
    assert_eq!(
        fresh.read(&condition("Q", InputMode::Pressed, 0)),
        Some(0.0)
    );
}

#[test]
fn listener_leases_share_one_thread_and_last_drop_stops_it() {
    let pid = unsafe { windows_sys::Win32::System::Threading::GetCurrentProcessId() };
    let first = InputCapture::new(pid, vec![KeyBinding::parse_input("Q").unwrap()]).unwrap();
    let second = InputCapture::new(pid, vec![KeyBinding::parse_input("Mouse 5").unwrap()]).unwrap();
    assert!(Arc::ptr_eq(&first.service, &second.service));
    // A queued configuration must survive contention with an observer. Holding
    // this guard gives the message thread time to encounter that contention.
    {
        let mut registry = second.service.registry.lock().unwrap();
        for watch in registry.watches.values_mut() {
            watch.ready = false;
        }
        second.service.thread.configure();
        std::thread::sleep(Duration::from_millis(100));
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let ready = {
            let registry = second.service.registry.lock().unwrap();
            registry
                .watches
                .get(&second.id)
                .is_some_and(|watch| watch.ready)
        };
        if ready {
            break;
        }
        assert!(
            Instant::now() < deadline && second.is_healthy(),
            "Windows input hooks did not start"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let service = Arc::downgrade(&second.service);
    drop(first);
    assert!(second.is_healthy());
    drop(second);
    assert!(service.upgrade().is_none());
}
