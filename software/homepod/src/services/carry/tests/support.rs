//! Helpers shared by the carry tests: scratch folders, a service and power readings.

use super::*;

pub(super) fn temp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("homepod-carry-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

pub(super) fn svc(tag: &str) -> (CarryService, Bus) {
    let bus = Bus::new();
    let s = CarryService::new_in(bus.clone(), &Config::default(), &temp(tag));
    (s, bus)
}

pub(super) fn battery(pct: f32, watts: f32) -> PowerInfo {
    PowerInfo {
        available: true,
        percent: pct,
        voltage: 11.4,
        current_a: watts / 11.4,
        watts,
        charging: false,
        runtime_min: Some(100),
        cycles: 0,
    }
}

pub(super) fn wall() -> PowerInfo {
    PowerInfo {
        available: true,
        percent: 80.0,
        voltage: 12.4,
        current_a: -0.5,
        watts: 6.0,
        charging: true,
        runtime_min: None,
        cycles: 0,
    }
}
