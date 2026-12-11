//! Text formatting for the clock, durations and timers.

use super::*;

/// Format local date/time for Clock Home (`(time, ampm, date)`).
pub fn format_clock(now: DateTime<Local>, use_24h: bool) -> (String, String, String) {
    let time = if use_24h {
        now.format("%H:%M").to_string()
    } else {
        now.format("%-I:%M").to_string()
    };
    let ampm = if use_24h {
        String::new()
    } else {
        now.format("%p").to_string()
    };
    let date = now.format("%A, %b %-d").to_string();
    (time, ampm, date)
}

/// Format audio duration (`M:SS` or `H:MM:SS`).
pub fn format_duration(secs: f64) -> String {
    let total = secs.max(0.0).floor() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Format remaining audio time (`-M:SS` or `-H:MM:SS`).
pub fn format_remaining(pos_s: f64, dur_s: f64) -> String {
    let rem = (dur_s - pos_s).max(0.0);
    format!("-{}", format_duration(rem))
}

/// Format timer countdown (`MM:SS` or `HH:MM:SS`).
pub fn format_countdown(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Format a recipe step's timer badge (e.g. `12:00` or `1h 05m`).
pub fn format_step_timer(secs: u64) -> String {
    if secs >= 3600 {
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        if m > 0 {
            format!("{h}h {m:02}m timer")
        } else {
            format!("{h}h timer")
        }
    } else {
        let m = secs / 60;
        let s = secs % 60;
        format!("{m:02}:{s:02} timer")
    }
}
