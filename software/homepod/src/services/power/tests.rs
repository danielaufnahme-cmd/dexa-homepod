//! Tests of `power`.

use super::*;

#[test]
fn charge_stops_at_the_health_limit_and_pre_trip_lifts_it_to_full() {
    let mut c = ChargeCutoff::default();
    // 80 % limit: cut at 80, charging again below 75.
    assert!(!c.update_limited(12.0, -1.0, 3.0, 2.0, 79.0, 80));
    assert!(c.update_limited(12.1, -1.0, 3.0, 2.0, 80.0, 80));
    assert!(c.update_limited(12.0, 0.2, 3.0, 2.0, 76.0, 80));
    assert!(!c.update_limited(11.9, 0.2, 3.0, 2.0, 74.9, 80));
    // Pre-trip 100 %: the same 80 % no longer cuts; only "full and no current for a minute" does.
    let mut c = ChargeCutoff::default();
    assert!(!c.update_limited(12.1, -1.0, 3.0, 2.0, 80.0, 100));
    assert!(!c.update_limited(12.3, -1.0, 3.0, 2.0, 95.0, 100));
    for _ in 0..31 {
        c.update_limited(12.6, 0.01, 3.0, 2.0, 100.0, 100);
    }
    assert!(c.cut);
    set_charge_limit(10);
    assert_eq!(charge_limit(), 50, "never below 50 %");
    set_charge_limit(100);
}

#[test]
fn cell_curve_is_monotonic_and_bounded() {
    assert_eq!(cell_percent(2.5), 0.0);
    assert_eq!(cell_percent(4.3), 100.0);
    assert!((cell_percent(3.80) - 50.0).abs() < 0.01);
    let mut last = -1.0;
    for mv in (3000..=4200).step_by(10) {
        let p = cell_percent(mv as f32 / 1000.0);
        assert!(p >= last);
        last = p;
    }
}

#[test]
fn watts_runtime_and_cycles() {
    let cfg = PowerConfig::default();
    let mut est = PowerEstimator::new(&cfg, 0.0);
    let info = est.update(11.4, 0.5, 2.0);
    assert!(info.available && !info.charging);
    assert!((info.watts - 5.7).abs() < 0.01);
    // 3S 3.5 Ah = 37.8 Wh; about half full at 5.7 W is roughly three hours.
    let mins = info.runtime_min.unwrap();
    assert!((120..=260).contains(&mins), "runtime {mins} min");
    assert_eq!(format_runtime(192), "3:12");

    // One hour at 3.5 A empties the pack once = one cycle.
    for _ in 0..1800 {
        est.update(11.0, 3.5, 2.0);
    }
    assert_eq!(est.update(11.0, 3.5, 2.0).cycles, 1);

    let charging = est.update(12.4, -1.0, 2.0);
    assert!(charging.charging);
    assert_eq!(charging.runtime_min, None);
}

#[test]
fn charge_is_cut_when_full_and_returns_after_a_drop() {
    let mut c = ChargeCutoff::default();
    for _ in 0..29 {
        assert!(!c.update(12.6, -0.02, 3.0, 2.0));
    }
    assert!(
        c.update(12.6, -0.02, 3.0, 2.0),
        "cut after a minute at full"
    );
    assert!(
        c.update(12.45, 0.3, 3.0, 2.0),
        "stays cut above 4.1 V a cell"
    );
    assert!(!c.update(12.2, 0.3, 3.0, 2.0));
    // Still taking current = not full yet.
    let mut c = ChargeCutoff::default();
    for _ in 0..100 {
        assert!(!c.update(12.6, -0.6, 3.0, 2.0));
    }
}

#[test]
fn history_keeps_24_hours_and_survives_a_restart() {
    let dir = std::env::temp_dir().join(format!("homepod-power-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let svc = PowerService::new_in(Bus::new(), &Config::default(), dir.clone());
    assert!(!svc.snapshot().available);
    let info = PowerInfo {
        available: true,
        voltage: 11.5,
        watts: 6.0,
        percent: 55.0,
        ..Default::default()
    };
    let now = 1_800_000_000;
    svc.record(&info, 1.25, now - 25 * 3600); // older than a day: dropped
    for i in 0..10 {
        svc.record(&info, 1.25, now - 600 + i * 60);
    }
    assert_eq!(svc.history().len(), 10);
    svc.persist();
    let again = PowerService::new_in(Bus::new(), &Config::default(), dir.clone());
    assert_eq!(again.history().len(), 10);
    assert!((again.store.lock().unwrap().discharged_ah - 1.25).abs() < 1e-9);
    let _ = std::fs::remove_dir_all(&dir);
}
