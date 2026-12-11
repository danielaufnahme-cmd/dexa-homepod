//! Display-mode & sysfs backlight state machine for Dexa HomePod.
//!
//! Modes: `Off`, `TouchWake` (3-minute inactivity sleep), `AlwaysOn`.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::bus::DisplayMode;
use crate::services::school::ScreenGuard;

pub const TOUCH_WAKE_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, Clone)]
pub struct SysfsBacklight {
    dir: PathBuf,
    max_brightness: u32,
}

impl SysfsBacklight {
    pub fn discover() -> Option<Self> {
        Self::discover_in(Path::new("/sys/class/backlight"))
    }

    pub fn discover_in(root: &Path) -> Option<Self> {
        let entries = fs::read_dir(root).ok()?;
        for entry in entries.flatten() {
            let dir = entry.path();
            if dir.join("brightness").exists() {
                let max_brightness = fs::read_to_string(dir.join("max_brightness"))
                    .ok()
                    .and_then(|s| s.trim().parse::<u32>().ok())
                    .filter(|&v| v > 0)
                    .unwrap_or(255);
                return Some(Self {
                    dir,
                    max_brightness,
                });
            }
        }
        None
    }

    pub fn set(&self, on: bool, brightness_norm: f32) {
        let bl_power = self.dir.join("bl_power");
        if bl_power.exists() {
            let _ = fs::write(&bl_power, if on { "0\n" } else { "1\n" });
        }
        let target = if on {
            let clamped = brightness_norm.clamp(0.05, 1.0);
            ((clamped * self.max_brightness as f32).round() as u32).clamp(1, self.max_brightness)
        } else {
            0
        };
        let _ = fs::write(self.dir.join("brightness"), format!("{target}\n"));
    }
}

#[derive(Debug)]
pub struct BacklightController {
    mode: DisplayMode,
    asleep: bool,
    night_mode: bool,
    ringing: bool,
    brightness: f32,
    sunrise_progress: f32,
    last_activity: Instant,
    timeout: Duration,
    sysfs: Option<SysfsBacklight>,
    /// Standby, a carry mode or a class recording holds the screen (`services::school::ScreenGuard`).
    guard: Option<ScreenGuard>,
    guard_asleep: bool,
    /// Battery saver: brightness range in percent and the screen auto-sleep (`None` on wall power).
    plan_range: Option<(u8, u8)>,
    plan_sleep: Option<Duration>,
}

impl BacklightController {
    pub fn new(brightness: f32) -> Self {
        Self::with_sysfs(brightness, SysfsBacklight::discover(), Instant::now())
    }

    pub fn with_sysfs(brightness: f32, sysfs: Option<SysfsBacklight>, now: Instant) -> Self {
        let ctrl = Self {
            mode: DisplayMode::default(),
            asleep: false,
            night_mode: false,
            ringing: false,
            brightness: brightness.clamp(0.05, 1.0),
            sunrise_progress: 0.0,
            last_activity: now,
            timeout: TOUCH_WAKE_TIMEOUT,
            sysfs,
            guard: None,
            guard_asleep: false,
            plan_range: None,
            plan_sleep: None,
        };
        ctrl.apply_hardware();
        ctrl
    }

    #[cfg(test)]
    pub fn mode(&self) -> DisplayMode {
        self.mode
    }

    pub fn is_screen_off(&self) -> bool {
        if self.guard.is_some() {
            return self.guard_asleep;
        }
        match self.mode {
            DisplayMode::Off => true,
            DisplayMode::TouchWake => self.asleep,
            // On battery "always on" sleeps too (20–30 s); a touch wakes it.
            DisplayMode::AlwaysOn => self.plan_sleep.is_some() && self.asleep,
        }
    }

    /// The mode sleeps on inactivity right now.
    fn sleeps(&self) -> bool {
        self.mode == DisplayMode::TouchWake
            || (self.mode == DisplayMode::AlwaysOn && self.plan_sleep.is_some())
    }

    /// Follow the battery saver: brightness range in percent and the auto-sleep in seconds (0 = none).
    /// The refresh rate is never part of this: the panel stays at 60 Hz. Returns true if `is_screen_off()` changed.
    pub fn set_plan(&mut self, range: Option<(u8, u8)>, sleep_secs: u32, now: Instant) -> bool {
        let sleep = (sleep_secs > 0).then(|| Duration::from_secs(sleep_secs as u64));
        if range == self.plan_range && sleep == self.plan_sleep {
            return false;
        }
        let was_off = self.is_screen_off();
        self.plan_range = range;
        if sleep != self.plan_sleep {
            self.plan_sleep = sleep;
            self.last_activity = now;
            if sleep.is_none() && self.mode == DisplayMode::AlwaysOn {
                self.asleep = false;
            }
        }
        self.apply_hardware();
        was_off != self.is_screen_off()
    }

    pub fn effective_brightness(&self) -> f32 {
        if let Some(b) = self.guard.and_then(|g| g.brightness) {
            return b.clamp(0.05, 1.0);
        }
        if self.sunrise_progress > 0.0 {
            let target = self.brightness.clamp(0.05, 1.0);
            return (0.05 + (target - 0.05) * self.sunrise_progress.clamp(0.0, 1.0))
                .clamp(0.05, 1.0);
        }
        let b = crate::services::power_save::clamp_brightness(self.brightness, self.plan_range);
        if self.night_mode {
            (b * 0.35).clamp(0.05, 1.0)
        } else {
            b.clamp(0.05, 1.0)
        }
    }

    pub fn apply_hardware(&self) {
        if let Some(sysfs) = &self.sysfs {
            sysfs.set(!self.is_screen_off(), self.effective_brightness());
        }
    }

    /// Change display mode; returns true if `is_screen_off()` changed.
    pub fn set_mode(&mut self, mode: DisplayMode, now: Instant) -> bool {
        let was_off = self.is_screen_off();
        self.mode = mode;
        match mode {
            DisplayMode::Off => {
                self.asleep = true;
            }
            DisplayMode::TouchWake | DisplayMode::AlwaysOn => {
                self.asleep = false;
                self.last_activity = now;
            }
        }
        self.apply_hardware();
        was_off != self.is_screen_off()
    }

    /// Wake the screen if in `TouchWake` (and reset inactivity timer);
    /// returns true if `is_screen_off()` changed.
    pub fn wake(&mut self, now: Instant) -> bool {
        let was_off = self.is_screen_off();
        self.last_activity = now;
        // Guarded: a touch, a toast or a new song never lights the screen in the bag. Only `guard_wake` does.
        if self.guard.is_some() {
            return false;
        }
        if self.sleeps() && self.asleep {
            self.asleep = false;
            self.apply_hardware();
        }
        was_off != self.is_screen_off()
    }

    pub fn set_night_mode(&mut self, on: bool) {
        self.night_mode = on;
        self.apply_hardware();
    }

    pub fn set_brightness(&mut self, brightness: f32) {
        self.brightness = brightness.clamp(0.05, 1.0);
        self.apply_hardware();
    }

    /// Update sunrise wake-up progress (`0.0..=1.0`); wakes `TouchWake` when > 0 and ramps brightness.
    /// Returns true if `is_screen_off()` changed.
    pub fn set_sunrise_progress(&mut self, progress: f32, now: Instant) -> bool {
        let was_off = self.is_screen_off();
        self.sunrise_progress = progress.clamp(0.0, 1.0);
        if self.sunrise_progress > 0.0 {
            self.last_activity = now;
            if self.mode == DisplayMode::TouchWake && self.asleep {
                self.asleep = false;
            }
        }
        self.apply_hardware();
        was_off != self.is_screen_off()
    }

    /// Track active ringing state; prevents `TouchWake` sleep while ringing.
    pub fn set_ringing(&mut self, active: bool, now: Instant) -> bool {
        self.ringing = active;
        if active {
            self.wake(now)
        } else {
            self.last_activity = now;
            false
        }
    }

    /// The radar says the desk is empty: sleep now, only in `TouchWake` and never while something rings.
    /// Returns true if the screen just turned off. The saved display mode is not touched.
    pub fn sleep_now(&mut self) -> bool {
        if self.mode == DisplayMode::TouchWake && !self.asleep && !self.ringing {
            self.asleep = true;
            self.apply_hardware();
            return true;
        }
        false
    }

    /// Put the screen under a guard (or lift it with `None`). `sleep_now` turns it off at once.
    /// Returns true if `is_screen_off()` changed.
    pub fn set_guard(&mut self, guard: Option<ScreenGuard>, sleep_now: bool, now: Instant) -> bool {
        let was_off = self.is_screen_off();
        match guard {
            Some(g) => {
                // A guard that only changes (brightness, idle time) keeps the screen as it is.
                let fresh = self.guard.is_none();
                self.guard = Some(g);
                if sleep_now {
                    self.guard_asleep = true;
                } else if fresh {
                    self.guard_asleep = was_off;
                    self.last_activity = now;
                }
            }
            None => {
                if self.guard.take().is_some() {
                    // Back to the normal rules, awake.
                    self.guard_asleep = false;
                    self.asleep = self.mode == DisplayMode::Off;
                    self.last_activity = now;
                }
            }
        }
        self.apply_hardware();
        was_off != self.is_screen_off()
    }

    /// The knob or POWER was clicked: light the guarded screen. Returns true if it just turned on.
    pub fn guard_wake(&mut self, now: Instant) -> bool {
        self.last_activity = now;
        if self.guard.is_some() && self.guard_asleep {
            self.guard_asleep = false;
            self.apply_hardware();
            return true;
        }
        false
    }

    /// Check inactivity timeout in `TouchWake`; returns true if screen just turned off.
    pub fn tick(&mut self, now: Instant) -> bool {
        if let Some(g) = self.guard {
            if !self.guard_asleep
                && !self.ringing
                && now.duration_since(self.last_activity) >= g.idle
            {
                self.guard_asleep = true;
                self.apply_hardware();
                return true;
            }
            return false;
        }
        if self.sleeps()
            && !self.asleep
            && !self.ringing
            && now.duration_since(self.last_activity) >= self.plan_sleep.unwrap_or(self.timeout)
        {
            self.asleep = true;
            self.apply_hardware();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests;
