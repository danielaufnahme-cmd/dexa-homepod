//! The POWER button: short and long presses.

use super::*;

/// A press shorter than this is a click.
pub const HOLD_START: Duration = Duration::from_millis(600);
pub(super) const STEP: Duration = Duration::from_secs(1);
pub(super) const DEBOUNCE: Duration = Duration::from_millis(40);
/// The "0" stays on screen this long before the power goes.
pub(super) const ZERO_SHOWN: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerEvt {
    /// Short press released: standby.
    Click,
    /// Show this number (3, 2, 1, 0).
    Countdown(u8),
    /// Released before 0: nothing happens.
    Cancelled,
    /// Held to 0: sync and power off.
    Shutdown,
}

/// POWER click / hold-to-shutdown. Time is passed in; feed it the button level often (every few 10 ms).
#[derive(Debug, Default)]
pub struct PowerButton {
    down_at: Option<Instant>,
    shown: Option<u8>,
    fired: bool,
}

impl PowerButton {
    pub fn update(&mut self, pressed: bool, now: Instant) -> Option<PowerEvt> {
        match (pressed, self.down_at) {
            (true, None) => {
                self.down_at = Some(now);
                self.shown = None;
                self.fired = false;
                None
            }
            (true, Some(t0)) => {
                if self.fired {
                    return None;
                }
                let held = now.duration_since(t0);
                if held < HOLD_START {
                    return None;
                }
                let steps = ((held - HOLD_START).as_millis() / STEP.as_millis()) as u8;
                if steps >= 3 {
                    if self.shown != Some(0) {
                        self.shown = Some(0);
                        return Some(PowerEvt::Countdown(0));
                    }
                    if held >= HOLD_START + STEP * 3 + ZERO_SHOWN {
                        self.fired = true;
                        return Some(PowerEvt::Shutdown);
                    }
                    return None;
                }
                let n = 3 - steps;
                if self.shown != Some(n) {
                    self.shown = Some(n);
                    return Some(PowerEvt::Countdown(n));
                }
                None
            }
            (false, Some(t0)) => {
                let held = now.duration_since(t0);
                let (shown, fired) = (self.shown, self.fired);
                *self = Self::default();
                if fired {
                    None
                } else if shown.is_some() {
                    Some(PowerEvt::Cancelled)
                } else if held >= DEBOUNCE {
                    Some(PowerEvt::Click)
                } else {
                    None
                }
            }
            (false, None) => None,
        }
    }

    /// The button is down and the countdown has not finished (the service ticks fast while this is true).
    pub fn active(&self) -> bool {
        self.down_at.is_some() && !self.fired
    }
}
