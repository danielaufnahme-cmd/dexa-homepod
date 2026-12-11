//! ICS / CalDAV calendar reader & writer with RFC 5545 VEVENT serialization,
//! CalDAV PROPFIND discovery (`current-user-principal` -> `calendar-home-set` -> calendar),
//! REPORT `calendar-query`, PUT create/update, and DELETE.

mod discovery;
mod fetch;
mod ics_read;
mod ics_write;
mod write;
mod xml;

use std::sync::atomic::AtomicU64;

use chrono::{DateTime, Local};
use serde::Deserialize;

#[cfg(test)]
use crate::config::Config;

pub use fetch::fetch_events;
pub use write::{create_event, delete_event, update_event};

// Public paths kept from the single-file module; some are only used by tests or other crates' callers.
#[allow(unused_imports)]
pub use discovery::discover_calendars;
#[allow(unused_imports)]
pub use ics_read::{filter_events, format_events, parse_ics, unfold_ics};
#[allow(unused_imports)]
pub use ics_write::format_vevent_ics;

/// Counter that keeps generated event UIDs unique within one run.
static UID_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct CalendarConfig {
    pub url: String,
    pub username: String,
    pub calendar_model: String,
}

impl Default for CalendarConfig {
    fn default() -> Self {
        Self {
            // No built-in server: the calendar stays off until `[calendar] url` is set.
            url: String::new(),
            username: String::new(),
            calendar_model: "claude-sonnet-5-5".to_string(),
        }
    }
}

/// The calendar has no address yet (`[calendar] url` is empty). Not a failure: callers show or say a plain
/// "not set up" instead of an error. Test with `is_not_configured`.
#[derive(Debug)]
pub struct NotConfigured;

impl std::fmt::Display for NotConfigured {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "No calendar is set up yet. Add its address under [calendar] url in config.toml.",
        )
    }
}
impl std::error::Error for NotConfigured {}

/// True when `e` is the "no calendar set up" answer.
pub fn is_not_configured(e: &anyhow::Error) -> bool {
    e.downcast_ref::<NotConfigured>().is_some()
}

/// Is a calendar address set?
#[cfg(test)]
pub fn is_configured(config: &Config) -> bool {
    !config
        .section::<CalendarConfig>("calendar")
        .url
        .trim()
        .is_empty()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarRange {
    Today,
    Tomorrow,
    Week,
    /// Today and the next `n` days (exam look-ahead of the class recorder).
    Days(u16),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarEvent {
    pub uid: String,
    pub summary: String,
    pub start: DateTime<Local>,
    pub end: Option<DateTime<Local>>,
    pub all_day: bool,
    pub location: String,
    pub description: String,
}

#[cfg(test)]
mod tests;
