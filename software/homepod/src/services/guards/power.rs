//! Wall-power outage alert and the POWER-button hold that shuts the device down.

use super::usb::on_battery;
use crate::bus::PowerInfo;
#[cfg(test)]
use crate::bus::{Bus, Event};
use std::time::{Duration, Instant};

/// Wall power lost: on battery for two readings in a row after at least 20 s of wall power.
#[derive(Debug, Default)]
pub struct OutageDetector {
    plugged_since: Option<Instant>,
    /// Was there steady wall power right before the current run of battery readings?
    had_wall_power: bool,
    battery_readings: u32,
    alerted: bool,
}

impl OutageDetector {
    /// Feed each power reading. Returns true once per outage.
    pub fn update(&mut self, p: &PowerInfo, now: Instant) -> bool {
        if !p.available {
            *self = Self::default();
            return false;
        }
        if on_battery(p) {
            if self.battery_readings == 0 {
                self.had_wall_power = self
                    .plugged_since
                    .is_some_and(|t| now.duration_since(t) >= Duration::from_secs(20));
                self.plugged_since = None;
            }
            self.battery_readings += 1;
            if self.battery_readings >= 2 && self.had_wall_power && !self.alerted {
                self.alerted = true;
                return true;
            }
        } else {
            self.battery_readings = 0;
            self.alerted = false;
            self.plugged_since.get_or_insert(now);
        }
        false
    }
}

/// POWER held for 4 seconds.
#[derive(Debug, Default)]
#[cfg(test)]
pub struct PowerHold {
    since: Option<Instant>,
    fired: bool,
}

#[cfg(test)]
pub const POWER_HOLD: Duration = Duration::from_secs(4);

#[cfg(test)]
impl PowerHold {
    /// Feed the button state every poll. True exactly once per hold, at the 4 s mark.
    pub fn update(&mut self, pressed: bool, now: Instant) -> bool {
        if !pressed {
            *self = Self::default();
            return false;
        }
        let since = *self.since.get_or_insert(now);
        if !self.fired && now.duration_since(since) >= POWER_HOLD {
            self.fired = true;
            return true;
        }
        false
    }
}

/// Powering off is only ever allowed on the device itself: the `pi` build with a GPIO chip present.
pub fn power_off_allowed() -> bool {
    cfg!(feature = "pi") && crate::gpio::available()
}

/// `sync`, then `poweroff`. On a PC (or the simulator) it only logs.
#[cfg(test)]
pub fn power_off_now(bus: &Bus) {
    if !power_off_allowed() {
        tracing::info!("power hold: would power off here (ignored: not the device)");
        bus.emit(Event::Toast("Power off (ignored on this machine)".into()));
        return;
    }
    crate::services::power_save::shutdown_now(bus, "power hold");
}
