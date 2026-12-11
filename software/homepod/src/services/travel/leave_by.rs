//! The 'leave by' maths: rush-hour traffic, when to leave, the countdown text and live flight data.

use chrono::{DateTime, Datelike, Local, Timelike};
use serde_json::Value;

use super::TravelSettings;
use crate::bus::TripItem;

/// How much longer the road takes at `when`: weekday rush hours cost `extra_pct` percent more.
pub fn traffic_factor(when: DateTime<Local>, extra_pct: u32) -> f32 {
    let weekday = when.weekday().number_from_monday() <= 5;
    let rush = matches!(when.hour(), 7..=8 | 16..=18);
    if weekday && rush {
        1.0 + extra_pct as f32 / 100.0
    } else {
        1.0
    }
}

/// When to leave home for a trip.
pub fn leave_by(
    depart: DateTime<Local>,
    delay_min: i32,
    kind: &str,
    travel_min: u32,
    s: &TravelSettings,
) -> DateTime<Local> {
    let buffer = match kind {
        "flight" => s.flight_buffer_min,
        "train" => s.train_buffer_min,
        _ => s.trip_buffer_min,
    };
    let be_there = depart + chrono::Duration::minutes(delay_min.max(0) as i64)
        - chrono::Duration::minutes(buffer as i64);
    // Traffic is judged for the time you would be on the road.
    let on_road = be_there - chrono::Duration::minutes(travel_min as i64);
    let road = (travel_min as f32 * traffic_factor(on_road, s.rush_hour_extra_pct)).round() as i64;
    be_there - chrono::Duration::minutes(road)
}

/// "Leave in 1 h 25 min" | "Leave in 12 min" | "Leave now" | "Should have left 8 min ago".
pub fn countdown_text(leave_by: DateTime<Local>, now: DateTime<Local>) -> String {
    let mins = (leave_by - now).num_seconds().div_euclid(60);
    match mins {
        m if m >= 24 * 60 => format!("Leave {}", leave_by.format("%a %H:%M")),
        m if m >= 60 => format!("Leave in {} h {:02} min", m / 60, m % 60),
        m if m >= 1 => format!("Leave in {m} min"),
        m if m >= -1 => "Leave now".into(),
        m => format!("Should have left {} min ago", -m),
    }
}

pub(super) fn status_text(delay_min: i32) -> String {
    if delay_min > 0 {
        format!("Delayed {delay_min} min")
    } else {
        "On time".into()
    }
}

/// Take delay, terminal and gate from an aviationstack `/v1/flights` answer. True = something changed.
pub fn apply_flight_json(v: &Value, trip: &mut TripItem) -> bool {
    let Some(flight) = v
        .get("data")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
    else {
        return false;
    };
    let before = trip.clone();
    let dep = &flight["departure"];
    if let Some(d) = dep.get("delay").and_then(Value::as_i64) {
        trip.delay_min = d.clamp(0, 24 * 60) as i32;
    }
    let short = |key: &str| {
        dep.get(key)
            .and_then(Value::as_str)
            .map(|s| s.trim().chars().take(6).collect::<String>())
            .filter(|s| !s.is_empty())
    };
    if let Some(t) = short("terminal") {
        trip.terminal = t;
    }
    if let Some(g) = short("gate") {
        trip.gate = g;
    }
    trip.status = match flight.get("flight_status").and_then(Value::as_str) {
        Some("cancelled") => "Cancelled".into(),
        _ => status_text(trip.delay_min),
    };
    *trip != before
}
