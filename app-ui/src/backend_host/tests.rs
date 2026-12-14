use super::*;

#[test]
fn readouts_group_large_values_and_keep_unknown_distinct_from_zero() {
    for (value, expected) in [
        (0, "0"),
        (999, "999"),
        (1000, "1,000"),
        (4347, "4,347"),
        (10_000_000, "10,000,000"),
        (i32::MIN, "-2,147,483,648"),
    ] {
        assert_eq!(grouped_number(value), expected);
    }
    assert_eq!(pool_text(None).as_str(), "—");
    assert_eq!(
        pool_text(Some(Pool {
            current: 0,
            maximum: 0
        }))
        .as_str(),
        "0/0"
    );
    assert_eq!(
        pool_text(Some(Pool {
            current: 4364,
            maximum: 4364
        }))
        .as_str(),
        "4,364/4,364"
    );
}

#[test]
fn explicit_quit_is_delivered_when_restore_requests_fill_the_queue() {
    let (commands, receiver) = mpsc::sync_channel(8);
    for _ in 0..8 {
        commands.send(BackendCommand::RequestStatus).unwrap();
    }
    let (done_tx, completion) = mpsc::channel();
    let stopped = Arc::new(AtomicBool::new(false));
    let worker_stopped = stopped.clone();
    let worker = thread::spawn(move || {
        // Model a worker finishing a read before it drains UI commands.
        thread::sleep(Duration::from_millis(10));
        while let Ok(command) = receiver.recv() {
            if matches!(command, BackendCommand::Shutdown) {
                worker_stopped.store(true, Ordering::Release);
                let _ = done_tx.send(());
                break;
            }
        }
    });
    let mut host = BackendHost {
        commands,
        completion,
        worker: Some(worker),
        bridge: None,
    };
    host.shutdown();
    assert!(stopped.load(Ordering::Acquire));
}

#[test]
fn presentation_failures_recover_and_stale_hidden_reads_cannot_publish() {
    let now = Instant::now();
    let mut tracker = FailureTracker::default();
    let mut display = DisplayState::default();
    let failure = || io::Error::other("Area metadata unavailable");
    assert!(display.finish_read(&mut tracker, Err(failure()), true, now));
    assert!(display.telemetry.is_none());
    assert_eq!(
        display.read_failure.as_ref().unwrap().reason,
        "Area metadata unavailable"
    );
    assert!(!display.read_failure.as_ref().unwrap().persistent);
    assert!(display.finish_read(
        &mut tracker,
        Err(failure()),
        true,
        now + poe2_auto_flask::runtime::READ_FAILURE_DELAY
    ));
    assert!(display.read_failure.as_ref().unwrap().persistent);
    let sample = Snapshot {
        life: Pool {
            current: 1,
            maximum: 1,
        },
        mana: None,
        shield: None,
        area: "Test".into(),
        character_name: None,
        present_skills: None,
    };
    assert!(display.finish_read(&mut tracker, Ok(sample.clone()), true, now));
    assert!(display.read_failure.is_none());
    assert_eq!(display.telemetry, Some(sample));
    assert!(display.finish_read(&mut tracker, Err(failure()), false, now));
    assert!(display.telemetry.is_none());
    assert!(display.read_failure.is_none());
    assert!(display.finish_read(
        &mut tracker,
        Err(failure()),
        true,
        now + Duration::from_secs(10)
    ));
    assert!(
        !display.read_failure.as_ref().unwrap().persistent,
        "restore begins a fresh grace period"
    );
}
