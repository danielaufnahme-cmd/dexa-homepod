//! The spoken one-line-per-trip summary for the voice tool.

use chrono::{DateTime, Local};

use super::describe;
use super::leave_by::countdown_text;
use crate::bus::TripItem;

/// One line per trip, for the voice tool.
pub fn spoken_list(trips: &[TripItem], now: DateTime<Local>) -> String {
    if trips.is_empty() {
        return "No trips are being tracked.".into();
    }
    trips
        .iter()
        .map(|t| {
            let mut line = format!(
                "#{} {}: departs {}",
                t.id,
                describe(t),
                t.depart.format("%a %-d %b %H:%M")
            );
            if !t.origin.is_empty() {
                line.push_str(&format!(" from {}", t.origin));
            }
            for (name, v) in [
                ("terminal", &t.terminal),
                ("gate", &t.gate),
                ("platform", &t.platform),
            ] {
                if !v.is_empty() {
                    line.push_str(&format!(", {name} {v}"));
                }
            }
            line.push_str(&format!(
                ". {}. {}.",
                t.status,
                countdown_text(t.leave_by, now)
            ));
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}
