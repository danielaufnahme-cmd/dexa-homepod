//! The persisted alarm and reminder records, and the helper that picks the next 'hour:00' for a reminder.

use chrono::{DateTime, Local, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};

use super::wake::SUNRISE_WINDOW_SECS;

/// One saved alarm.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlarmItem {
    pub id: u64,
    pub hour: u8,
    pub minute: u8,
    pub label: String,
    /// The song of the removed "alarm song" feature: kept so an older alarms file keeps it when saved, never played
    /// (every alarm rings with the standard sound).
    pub music_query: Option<String>,
    pub briefing: bool,
    pub repeat_daily: bool,
    pub enabled: bool,
    pub last_fired_date: Option<NaiveDate>,
    /// Kept from the removed anti-oversleep mode (delete/removed-r5/REMOVED.md) so older alarm files keep it;
    /// never read.
    #[serde(default)]
    pub anti_oversleep: bool,
    /// Minutes of sunrise glow (screen brightness and warm colour) before the alarm; 0 = none.
    #[serde(default = "default_sunrise_minutes")]
    pub sunrise_minutes: u32,
    /// Alarm music (and briefing) starts quietly and fades up to the set volume over `RAMP_SECS`.
    #[serde(default)]
    pub gentle_ramp: bool,
}

pub(super) fn default_sunrise_minutes() -> u32 {
    (SUNRISE_WINDOW_SECS / 60) as u32
}

/// What makes a reminder fire: the clock or a face being seen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ReminderTrigger {
    /// At a set time (the classic reminder).
    Time(DateTime<Local>),
    /// The next time Face ID recognizes this person (None = any enrolled user).
    OnFaceSeen { user_name: Option<String> },
    /// The first Face ID recognition on or after `start_hour`, e.g. next morning at the desk.
    OnNextMorningSight {
        user_name: Option<String>,
        start_hour: u8,
    },
}

impl Default for ReminderTrigger {
    /// Only for reminders saved before triggers existed: replaced by `Time(at)` when loading.
    fn default() -> Self {
        Self::Time(DateTime::<Local>::default())
    }
}

impl ReminderTrigger {
    /// Does this trigger wait for a clock time (not for a face)?
    pub fn is_time(&self) -> bool {
        matches!(self, Self::Time(_))
    }

    /// "when Ana is next seen" | "next morning (from 6:00) when anyone is seen" | "at 14:30 Dec 8".
    pub fn describe(&self) -> String {
        let who = |n: &Option<String>| n.clone().unwrap_or_else(|| "anyone".into());
        match self {
            Self::Time(at) => format!("at {}", at.format("%H:%M %b %-d")),
            Self::OnFaceSeen { user_name } => format!("when {} is next seen", who(user_name)),
            Self::OnNextMorningSight {
                user_name,
                start_hour,
            } => {
                format!(
                    "next morning (from {start_hour}:00) when {} is seen",
                    who(user_name)
                )
            }
        }
    }
}

/// One saved reminder.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReminderItem {
    pub id: u64,
    pub text: String,
    /// `Time`: when it fires. Face triggers: from when it may fire (now, or the next `start_hour`).
    pub at: DateTime<Local>,
    pub fired: bool,
    #[serde(default)]
    pub trigger: ReminderTrigger,
}

/// The next time the clock shows `hour`:00 after `now`.
pub fn next_hour_after(now: DateTime<Local>, hour: u8) -> DateTime<Local> {
    let at = |date: NaiveDate| {
        date.and_hms_opt(hour.min(23) as u32, 0, 0)
            .and_then(|n| Local.from_local_datetime(&n).earliest())
    };
    let today = now.date_naive();
    match at(today) {
        Some(t) if t > now => t,
        _ => at(today + chrono::Duration::days(1)).unwrap_or(now + chrono::Duration::days(1)),
    }
}
