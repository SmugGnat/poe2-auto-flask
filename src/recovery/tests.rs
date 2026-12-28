use super::*;
use crate::config::PercentRange;

fn pool(current: i32) -> VitalPool {
    VitalPool {
        current,
        total: 100,
        reserved_flat: 0,
        reserved_fraction: 0,
    }
}

fn vitals(life: i32, mana: i32) -> LiveVitals {
    LiveVitals {
        health: pool(life),
        mana: Some(pool(mana)),
        energy_shield: None,
    }
}

fn fixed(ms: u32) -> TimeRange {
    TimeRange {
        enabled: true,
        min_ms: ms,
        max_ms: ms,
    }
}

#[test]
fn defaults_keep_fixed_thresholds_and_legacy_emergency_cutoff() {
    let mut timers = RecoveryTimers::default();
    let mut c = Config::default();
    let now = Instant::now();
    let d = timers.update(&c, vitals(60, 30), now);
    assert!(d.life && d.mana && !d.critical && !d.reacting);
    assert_eq!(d.emergency_percent, 25.0);
    assert_eq!(timers.thresholds(), [None; 2]);
    c.health.threshold_percent = 40.0;
    let d = timers.update(&c, vitals(41, 31), now);
    assert!(!d.life && !d.mana);
    assert_eq!(d.emergency_percent, 20.0);
}

#[test]
fn threshold_is_stable_across_ticks_until_sent_and_reaction_is_drawn_once() {
    let mut c = Config::default();
    c.health.random_threshold.enabled = true;
    c.health.reaction_delay.enabled = true;
    c.mana.random_threshold = PercentRange {
        enabled: true,
        min: 22.5,
        max: 22.5,
    };
    let mut timers = RecoveryTimers::default();
    let now = Instant::now();
    let low = vitals(10, 23);
    let d = timers.update(&c, low, now);
    assert!(!d.life && !d.mana && d.reacting);
    let current = timers.thresholds();
    assert!((40.0..=60.0).contains(&current[0].unwrap()));
    assert_eq!(current[1], Some(22.5));
    let deadline = timers.life.react_at.unwrap();
    assert!((100..=300).contains(&(deadline - now).as_millis()));
    for ms in [1, 20, 99] {
        assert!(!timers.update(&c, low, now + Duration::from_millis(ms)).life);
        assert_eq!(timers.thresholds(), current);
        assert_eq!(timers.life.react_at, Some(deadline));
    }
    assert!(timers.update(&c, low, deadline).life);
    timers.sent(true, deadline, false);
    assert_eq!(timers.life.react_at, None);
    assert!((40.0..=60.0).contains(&timers.thresholds()[0].unwrap()));
    assert_eq!(timers.thresholds()[1], current[1]);
}

#[test]
fn recovery_pause_and_missing_mana_restart_only_the_relevant_delays() {
    let mut c = Config::default();
    c.health.reaction_delay = fixed(300);
    c.mana.reaction_delay = fixed(300);
    let mut timers = RecoveryTimers::default();
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    timers.update(&c, vitals(51, 21), now);
    timers.update(&c, vitals(61, 21), at(100));
    let d = timers.update(&c, vitals(51, 21), at(300));
    assert!(!d.life && d.mana);
    let mut missing = vitals(51, 21);
    missing.mana = None;
    timers.update(&c, missing, at(400));
    let d = timers.update(&c, vitals(51, 21), at(600));
    assert!(d.life && !d.mana);
    timers.cancel_reactions();
    let d = timers.update(&c, vitals(51, 21), at(1200));
    assert!(!d.life && !d.mana);
}

#[test]
fn critical_bypasses_delay_and_can_cut_one_interval_short_per_episode() {
    let mut c = Config::default();
    c.health.critical_enabled = true;
    c.health.reaction_delay = fixed(300);
    c.health.repeat_interval = fixed(2000);
    let mut timers = RecoveryTimers::default();
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    assert!(!timers.update(&c, vitals(51, 100), now).life);
    assert!(timers.update(&c, vitals(51, 100), at(300)).life);
    timers.sent(true, at(300), false);
    let critical = vitals(25, 100);
    let d = timers.update(&c, critical, at(450));
    assert!(d.life && d.critical);
    // A denied preflight cannot spend the bypass.
    assert!(timers.update(&c, critical, at(500)).life);
    timers.sent(true, at(500), true);
    timers.cancel_reactions();
    assert!(!timers.update(&c, critical, at(2400)).life);
    assert!(timers.update(&c, critical, at(2500)).life);
    timers.sent(true, at(2500), true);
    assert!(!timers.update(&c, vitals(26, 100), at(2600)).life);
    assert!(timers.update(&c, critical, at(2700)).life);
}

#[test]
fn critical_never_bypasses_a_disabled_dead_or_ci_like_life_pool() {
    let mut c = Config::default();
    c.health.critical_enabled = true;
    c.health.critical_percent = 99.0;
    c.health.threshold_percent = 20.0;
    let mut timers = RecoveryTimers::default();
    let now = Instant::now();
    let mut v = vitals(98, 100);
    assert!(timers.update(&c, v, now).life);
    assert!(!timers.update(&c, vitals(0, 0), now).life);
    v.health = VitalPool {
        total: 1,
        ..pool(1)
    };
    v.energy_shield = Some(pool(0));
    assert!(!timers.update(&c, v, now).life);
    c.health.enabled = false;
    assert!(!timers.update(&c, vitals(15, 0), now).life);
}

#[test]
fn elapsed_interval_never_creates_demand_and_reset_drops_previous_deadlines() {
    let mut c = Config::default();
    c.mana.repeat_interval = fixed(1000);
    c.mana.reaction_delay = fixed(0);
    let mut timers = RecoveryTimers::default();
    let now = Instant::now();
    let low = vitals(100, 20);
    assert!(timers.update(&c, low, now).mana);
    timers.sent(false, now, false);
    assert!(
        !timers
            .update(&c, low, now + Duration::from_millis(999))
            .mana
    );
    assert!(
        !timers
            .update(&c, vitals(100, 90), now + Duration::from_secs(1))
            .mana
    );
    timers.sent(false, now + Duration::from_secs(2), false);
    timers.reset();
    assert!(timers.update(&c, low, now + Duration::from_secs(2)).mana);
}
