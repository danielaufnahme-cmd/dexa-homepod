//! The up/down state machine of one server, certificate warnings and the downtime text.

use super::*;

/// What one observation changed: nothing, went down, or came back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transition {
    None,
    WentDown,
    /// Back up; `downtime_s` counts from the first failed check of the outage.
    Recovered {
        downtime_s: u64,
    },
}

/// Counts consecutive failures to decide when a server is down or back.
#[derive(Debug, Clone)]
pub struct Tracker {
    up: bool,
    fails: u32,
    first_fail: Option<u64>,
    down_since: Option<u64>,
}

impl Default for Tracker {
    fn default() -> Self {
        Self {
            up: true,
            fails: 0,
            first_fail: None,
            down_since: None,
        }
    }
}

impl Tracker {
    /// Feed one check result. `need` consecutive failures make it "down"; the first success brings it back.
    pub fn observe(&mut self, ok: bool, now: u64, need: u32) -> Transition {
        if ok {
            let t = match (self.up, self.down_since) {
                (false, Some(since)) => Transition::Recovered {
                    downtime_s: now.saturating_sub(since),
                },
                (false, None) => Transition::Recovered { downtime_s: 0 },
                _ => Transition::None,
            };
            *self = Self::default();
            return t;
        }
        self.fails += 1;
        self.first_fail.get_or_insert(now);
        if self.up && self.fails >= need.max(1) {
            self.up = false;
            self.down_since = self.first_fail;
            return Transition::WentDown;
        }
        Transition::None
    }

    /// Is the server counted as up?
    pub fn is_up(&self) -> bool {
        self.up
    }

    /// Has the latest check failed (even before the server counts as down)?
    pub fn failing(&self) -> bool {
        self.fails > 0
    }

    /// Unix time the server went down, if it is down.
    pub fn down_since(&self) -> Option<u64> {
        self.down_since
    }
}

/// True once when the certificate is close to expiry; re-armed when it is renewed.
pub fn cert_warning(days_left: i64, warned: &mut bool) -> bool {
    if days_left >= CERT_WARN_DAYS {
        *warned = false;
        return false;
    }
    !std::mem::replace(warned, true)
}

/// Whole days from `now` until `not_after` (both unix seconds); negative once expired.
pub fn days_until(not_after: i64, now: i64) -> i64 {
    (not_after - now).div_euclid(86_400)
}

/// A short text for how long a server was down, like "45 s", "12 min", "2 h 5 min" or "3 d 4 h".
pub fn fmt_downtime(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs} s"),
        60..=3599 => format!("{} min", secs / 60),
        3600..=86_399 => format!("{} h {} min", secs / 3600, secs % 3600 / 60),
        _ => format!("{} d {} h", secs / 86_400, secs % 86_400 / 3600),
    }
}
