//! Tests of the gentle alarm ramp, the sunrise glow and the alarm wake-up options.

use chrono::{Local, TimeZone};

use super::*;

#[test]
fn the_gentle_ramp_rises_smoothly_and_never_passes_the_set_volume() {
    let (start, target) = (0.04, 0.5);
    assert_eq!(ramp_volume(0.0, 90.0, start, target), start);
    assert!((ramp_volume(45.0, 90.0, start, target) - 0.27).abs() < 0.01);
    assert_eq!(ramp_volume(90.0, 90.0, start, target), target);
    assert_eq!(ramp_volume(500.0, 90.0, start, target), target);
    let mut prev = 0.0;
    for i in 0..=180 {
        let v = ramp_volume(i as f32 * 0.5, 90.0, start, target);
        assert!(
            v >= prev - 1e-6 && v <= target + 1e-6 && v >= start - 1e-6,
            "{i}: {v}"
        );
        prev = v;
    }
    // a quiet target stays quiet: the start is never above it
    assert!(ramp_volume(0.0, 90.0, 0.8, 0.3) <= 0.3);
    assert_eq!(ramp_volume(10.0, 0.0, 0.1, 0.4), 0.4);
    assert!(ramp_volume(-5.0, 90.0, 0.1, 0.4) >= 0.1);
}

#[test]
fn the_sunrise_follows_each_alarms_own_minutes() {
    let now = Local.with_ymd_and_hms(2026, 12, 9, 6, 50, 0).unwrap();
    let mk = |sunrise_minutes| AlarmItem {
        id: 1,
        hour: 7,
        minute: 0,
        label: String::new(),
        music_query: None,
        briefing: false,
        repeat_daily: true,
        enabled: true,
        last_fired_date: None,
        anti_oversleep: false,
        sunrise_minutes,
        gentle_ramp: false,
    };
    // 10 minutes before a 07:00 alarm: a 20-minute sunrise is half done, a 10-minute one just starts, off stays dark
    assert!((compute_sunrise_progress(&[mk(20)], now) - 0.5).abs() < 0.01);
    assert!(compute_sunrise_progress(&[mk(10)], now) < 0.01);
    assert_eq!(compute_sunrise_progress(&[mk(0)], now), 0.0);
    assert!((compute_sunrise_progress(&[mk(5)], now)).abs() < f32::EPSILON); // not started yet
    let (b0, c0) = sunrise_look(0.0);
    let (b1, c1) = sunrise_look(1.0);
    assert!(b0 < 0.1 && (b1 - 1.0).abs() < 1e-6);
    assert!(c0[0] > c0[2] && c1[0] == 255); // warm: red above blue all the way
    assert!(c1[2] > c0[2]);
}

#[test]
fn wake_options_are_stored_with_the_alarm() {
    let dir = std::env::temp_dir().join(format!("homepod-wake-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let svc = TimerService::new_in(Bus::new(), dir.clone());
    let a = svc.add_alarm(7, 0, "Work", false, true).unwrap();
    assert_eq!((a.sunrise_minutes, a.gentle_ramp), (10, false));
    assert!(svc.set_alarm_wake(a.id, Some(25), Some(true)).unwrap());
    assert!(!svc.set_alarm_wake(99, Some(5), None).unwrap());
    assert!(svc.set_alarm_wake(a.id, Some(90), None).is_err());
    let again = TimerService::new_in(Bus::new(), dir);
    let got = again
        .list_all()
        .1
        .into_iter()
        .find(|x| x.id == a.id)
        .unwrap();
    assert_eq!((got.sunrise_minutes, got.gentle_ramp), (25, true));
}
