//! Timers, alarms, reminders, morning briefing, memory, calendar, lists and meetings tools.

mod briefing;
mod calendar;
mod meetings;
mod memory;
mod shopping;
mod timers;
mod voice_notes;

pub use briefing::MorningBriefingTool;
pub use calendar::{CalendarReadTool, CalendarWriteTool};
pub use meetings::{MeetingsLatestTool, MeetingsSearchTool};
pub use memory::MemoryTool;
pub use shopping::ShoppingListTool;
pub use timers::TimerAlarmReminderTool;
pub use voice_notes::VoiceNotesTool;

use chrono::{DateTime, Local};

/// A local date-time from the model: RFC 3339 or `YYYY-MM-DDTHH:MM`.
pub(super) fn parse_local_iso(iso: &str) -> anyhow::Result<DateTime<Local>> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(iso) {
        return Ok(dt.with_timezone(&Local));
    }
    chrono::NaiveDateTime::parse_from_str(iso, "%Y-%m-%dT%H:%M")
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(iso, "%Y-%m-%dT%H:%M:%S"))
        .ok()
        .and_then(|ndt| ndt.and_local_timezone(Local).earliest())
        .ok_or_else(|| anyhow::anyhow!("'{iso}' is not a date-time (use YYYY-MM-DDTHH:MM)"))
}
