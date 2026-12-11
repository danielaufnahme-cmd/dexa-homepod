//! Fan pause: the cooler PWM goes to 0 while the mic is busy, only while the CPU is cool.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FanAction {
    Keep,
    Pause,
    Restore,
}

/// A paused fan only starts again from 5 degrees below the limit, so it does not flap at the edge.
pub(super) const FAN_HYSTERESIS_C: f32 = 5.0;

/// The battery saver's fan hold on top of the normal "quiet" rule: with a hold the fan is paused below the hold's
/// temperature whatever else is going on.
pub fn fan_hold(quiet: bool, max_temp_c: f32, hold_below_c: Option<f32>) -> (bool, f32) {
    match hold_below_c {
        Some(t) => (true, t),
        None => (quiet, max_temp_c),
    }
}

/// `quiet` = the mic is listening, a call runs or a meeting records. Unknown temperature never pauses.
pub fn fan_decision(quiet: bool, temp_c: Option<f32>, paused: bool, max_temp_c: f32) -> FanAction {
    let Some(t) = temp_c else {
        return if paused {
            FanAction::Restore
        } else {
            FanAction::Keep
        };
    };
    if t >= max_temp_c || !quiet {
        return if paused {
            FanAction::Restore
        } else {
            FanAction::Keep
        };
    }
    if !paused && t < max_temp_c - FAN_HYSTERESIS_C {
        FanAction::Pause
    } else {
        FanAction::Keep
    }
}

/// The Pi 5 cooler's hwmon files. `root` is `/sys/class/hwmon` (a temp dir in tests).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FanPaths {
    pub pwm: PathBuf,
    pub enable: PathBuf,
}

pub fn find_fan(root: &Path) -> Option<FanPaths> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    dirs.sort();
    dirs.into_iter().find_map(|d| {
        let (pwm, enable) = (d.join("pwm1"), d.join("pwm1_enable"));
        (pwm.is_file() && enable.is_file()).then_some(FanPaths { pwm, enable })
    })
}

/// Holds the fan paused; puts it back to automatic control on drop (exit, panic unwinding, shutdown).
pub struct FanGuard {
    paths: FanPaths,
    paused: bool,
}

impl FanGuard {
    pub fn new(paths: FanPaths) -> Self {
        Self {
            paths,
            paused: false,
        }
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn pause(&mut self) {
        // 1 = manual, then speed 0.
        if std::fs::write(&self.paths.enable, "1").is_ok()
            && std::fs::write(&self.paths.pwm, "0").is_ok()
        {
            self.paused = true;
        } else {
            self.restore();
        }
    }

    pub fn restore(&mut self) {
        // 2 = automatic (the kernel's thermal control).
        let _ = std::fs::write(&self.paths.enable, "2");
        self.paused = false;
    }
}

impl Drop for FanGuard {
    fn drop(&mut self) {
        if self.paused {
            self.restore();
        }
    }
}

pub fn read_cpu_temp(zone_root: &Path) -> Option<f32> {
    let raw = std::fs::read_to_string(zone_root.join("thermal_zone0/temp")).ok()?;
    Some(raw.trim().parse::<f32>().ok()? / 1000.0)
}
