//! Tests of `guards`.

use super::travel::save_travel;
use super::*;
use crate::bus::Bus;
use crate::bus::PowerInfo;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn temp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("homepod-guards-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn fan_pauses_only_when_quiet_and_cool() {
    use FanAction::*;
    assert_eq!(fan_decision(true, Some(60.0), false, 75.0), Pause);
    assert_eq!(fan_decision(false, Some(60.0), false, 75.0), Keep);
    // Hot: never pause, and restore a paused fan.
    assert_eq!(fan_decision(true, Some(75.0), false, 75.0), Keep);
    assert_eq!(fan_decision(true, Some(75.0), true, 75.0), Restore);
    assert_eq!(fan_decision(true, Some(90.0), true, 75.0), Restore);
    // Quiet time over: restore.
    assert_eq!(fan_decision(false, Some(50.0), true, 75.0), Restore);
    // Staying paused while quiet and cool; no flapping near the limit.
    assert_eq!(fan_decision(true, Some(72.0), true, 75.0), Keep);
    assert_eq!(fan_decision(true, Some(72.0), false, 75.0), Keep);
    // Unknown temperature is never a reason to pause.
    assert_eq!(fan_decision(true, None, false, 75.0), Keep);
    assert_eq!(fan_decision(true, None, true, 75.0), Restore);
}

#[test]
fn fan_files_are_found_paused_and_restored() {
    let root = temp("fan");
    assert_eq!(find_fan(&root), None);
    assert_eq!(find_fan(&root.join("nope")), None);
    let hw = root.join("hwmon2");
    std::fs::create_dir_all(root.join("hwmon0")).unwrap();
    std::fs::create_dir_all(&hw).unwrap();
    std::fs::write(hw.join("pwm1"), "120").unwrap();
    std::fs::write(hw.join("pwm1_enable"), "2").unwrap();
    let paths = find_fan(&root).expect("fan found");
    let mut g = FanGuard::new(paths);
    g.pause();
    assert!(g.paused());
    assert_eq!(std::fs::read_to_string(hw.join("pwm1")).unwrap(), "0");
    assert_eq!(
        std::fs::read_to_string(hw.join("pwm1_enable")).unwrap(),
        "1"
    );
    g.restore();
    assert_eq!(
        std::fs::read_to_string(hw.join("pwm1_enable")).unwrap(),
        "2"
    );
    // Dropping a paused guard puts the fan back too.
    g.pause();
    drop(g);
    assert_eq!(
        std::fs::read_to_string(hw.join("pwm1_enable")).unwrap(),
        "2"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn cpu_temperature_is_read_in_degrees() {
    let root = temp("temp");
    assert_eq!(read_cpu_temp(&root), None);
    std::fs::create_dir_all(root.join("thermal_zone0")).unwrap();
    std::fs::write(root.join("thermal_zone0/temp"), "61250\n").unwrap();
    assert_eq!(read_cpu_temp(&root), Some(61.25));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn usb_cut_only_on_battery_and_low() {
    use UsbAction::*;
    let cut = |bat, pct, done| usb_decision(UsbMode::Cut, bat, pct, 20.0, done);
    assert_eq!(cut(true, 50.0, false), Keep);
    assert_eq!(cut(true, 20.0, false), Cut);
    assert_eq!(cut(true, 12.0, true), Keep, "already cut");
    // Plugged in: nothing to do while nothing was cut; restore after a cut.
    assert_eq!(cut(false, 10.0, false), Keep);
    assert_eq!(cut(false, 10.0, true), Restore);
    // Warn mode warns once, and warns again after a charge.
    assert_eq!(usb_decision(UsbMode::Warn, true, 15.0, 20.0, false), Warn);
    assert_eq!(usb_decision(UsbMode::Warn, true, 15.0, 20.0, true), Keep);
    assert_eq!(
        usb_decision(UsbMode::Warn, false, 15.0, 20.0, true),
        Restore
    );
    assert_eq!(UsbMode::parse("warn"), UsbMode::Warn);
    assert_eq!(UsbMode::parse("cut"), UsbMode::Cut);
    assert_eq!(UsbMode::parse("anything"), UsbMode::Cut);
}

#[test]
fn battery_detection_and_uhubctl_arguments() {
    let p = |charging: bool, a: f32| PowerInfo {
        available: true,
        charging,
        current_a: a,
        ..Default::default()
    };
    assert!(on_battery(&p(false, 0.6)));
    assert!(!on_battery(&p(true, -1.0)));
    assert!(!on_battery(&p(false, 0.0)), "idle on a wall adapter");
    assert!(
        !on_battery(&PowerInfo {
            current_a: 1.0,
            ..Default::default()
        }),
        "no sensor"
    );
    let cfg = UsbGuardConfig {
        location: "2".into(),
        ports: "1-4".into(),
        ..Default::default()
    };
    assert_eq!(
        uhubctl_args(&cfg, false),
        ["-a", "off", "-l", "2", "-p", "1-4"]
    );
    assert_eq!(uhubctl_args(&UsbGuardConfig::default(), true), ["-a", "on"]);
}

#[test]
fn travel_mode_caps_and_restores_the_cpu() {
    let root = temp("cpu");
    for i in 0..2 {
        let d = root.join(format!("cpu{i}/cpufreq"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("scaling_governor"), "ondemand\n").unwrap();
        std::fs::write(d.join("scaling_max_freq"), "2400000\n").unwrap();
    }
    std::fs::create_dir_all(root.join("cpuidle")).unwrap(); // not a core
    let cfg = TravelModeConfig::default();
    let mut saved = TravelSaved::default();
    assert!(cpu_cap(&root, &cfg, &mut saved));
    for i in 0..2 {
        let d = root.join(format!("cpu{i}/cpufreq"));
        assert_eq!(
            std::fs::read_to_string(d.join("scaling_governor")).unwrap(),
            "powersave"
        );
        assert_eq!(
            std::fs::read_to_string(d.join("scaling_max_freq")).unwrap(),
            "1000000"
        );
    }
    assert_eq!(saved.governor.as_deref(), Some("ondemand"));
    // A second cap keeps the first saved values.
    assert!(cpu_cap(&root, &cfg, &mut saved));
    assert_eq!(saved.max_khz.as_deref(), Some("2400000"));
    cpu_uncap(&root, &saved);
    let d = root.join("cpu1/cpufreq");
    assert_eq!(
        std::fs::read_to_string(d.join("scaling_governor")).unwrap(),
        "ondemand"
    );
    assert_eq!(
        std::fs::read_to_string(d.join("scaling_max_freq")).unwrap(),
        "2400000"
    );
    // No cpufreq at all (a desktop VM): nothing happens.
    let empty = temp("cpu-none");
    assert!(!cpu_cap(&empty, &cfg, &mut TravelSaved::default()));
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&empty);
}

#[test]
fn travel_state_survives_a_restart() {
    let dir = temp("travel");
    assert_eq!(load_travel(&dir), TravelSaved::default());
    let s = TravelSaved {
        on: true,
        brightness: Some(0.8),
        vision_enabled: Some(true),
        governor: Some("ondemand".into()),
        max_khz: None,
    };
    save_travel(&dir, &s);
    assert_eq!(load_travel(&dir), s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn outage_needs_wall_power_first_then_two_battery_readings() {
    let t0 = Instant::now();
    let wall = PowerInfo {
        available: true,
        charging: true,
        current_a: -0.8,
        percent: 80.0,
        ..Default::default()
    };
    let bat = PowerInfo {
        available: true,
        charging: false,
        current_a: 0.6,
        percent: 79.0,
        ..Default::default()
    };
    let s = |n: u64| t0 + Duration::from_secs(n);
    // Started on battery: that is not an outage.
    let mut d = OutageDetector::default();
    assert!(!d.update(&bat, s(0)) && !d.update(&bat, s(6)) && !d.update(&bat, s(12)));
    // Plugged in for a while, then lost: alert on the second battery reading, only once.
    let mut d = OutageDetector::default();
    assert!(!d.update(&wall, s(0)));
    assert!(!d.update(&wall, s(30)));
    assert!(!d.update(&bat, s(36)), "one reading could be a glitch");
    assert!(d.update(&bat, s(42)));
    assert!(!d.update(&bat, s(48)));
    // Power back, then lost again: a new alert.
    assert!(!d.update(&wall, s(60)));
    assert!(!d.update(&wall, s(90)));
    assert!(!d.update(&bat, s(96)));
    assert!(d.update(&bat, s(102)));
    // Plugged in only 6 s ago does not count (a loose plug).
    let mut d = OutageDetector::default();
    assert!(!d.update(&wall, s(0)));
    assert!(!d.update(&bat, s(6)));
    assert!(!d.update(&bat, s(12)));
    // No sensor resets everything.
    assert!(!d.update(&PowerInfo::default(), s(20)));
}

#[test]
fn power_hold_fires_once_after_four_seconds() {
    let t0 = Instant::now();
    let at = |ms: u64| t0 + Duration::from_millis(ms);
    let mut h = PowerHold::default();
    assert!(!h.update(true, at(0)));
    assert!(!h.update(true, at(3900)));
    assert!(h.update(true, at(4000)));
    assert!(!h.update(true, at(6000)), "only once per hold");
    assert!(!h.update(false, at(6100)));
    // Released early: nothing, and a new hold starts from zero.
    assert!(!h.update(true, at(7000)));
    assert!(!h.update(false, at(9000)));
    assert!(!h.update(true, at(10000)));
    assert!(h.update(true, at(14000)));
}

#[test]
fn power_off_is_never_allowed_on_a_pc_build() {
    // Development builds do not have the `pi` feature, and a PC has no header chip.
    if !cfg!(feature = "pi") {
        assert!(!power_off_allowed());
    }
    power_off_now(&Bus::new()); // logs only here
}
