//! Parsing ICS text into events, filtering by range and formatting for speech / display.

use super::{CalendarEvent, CalendarRange};
use chrono::{DateTime, Duration, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};

/// Unfold RFC 5545 continuation lines (CRLF or LF followed by space/tab).
pub fn unfold_ics(raw: &str) -> Vec<String> {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<String> = Vec::new();
    for line in normalized.split('\n') {
        if let Some(rest) = line.strip_prefix(' ').or_else(|| line.strip_prefix('\t')) {
            if let Some(prev) = lines.last_mut() {
                prev.push_str(rest);
                continue;
            }
        }
        lines.push(line.to_string());
    }
    lines
}

pub(super) fn unescape_ics_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') | Some('N') => out.push('\n'),
                Some(',') => out.push(','),
                Some(';') => out.push(';'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Parse an ICS date/datetime value into `(DateTime<Local>, all_day)`.
pub(super) fn parse_ics_dt(val: &str) -> Option<(DateTime<Local>, bool)> {
    let v = val.trim();
    if v.len() == 8 && v.bytes().all(|b| b.is_ascii_digit()) {
        let d = NaiveDate::parse_from_str(v, "%Y%m%d").ok()?;
        let ndt = d.and_hms_opt(0, 0, 0)?;
        let dt = Local.from_local_datetime(&ndt).earliest()?;
        return Some((dt, true));
    }
    if let Some(utc_str) = v.strip_suffix('Z') {
        let ndt = NaiveDateTime::parse_from_str(utc_str, "%Y%m%dT%H%M%S").ok()?;
        let utc_dt = DateTime::<Utc>::from_naive_utc_and_offset(ndt, Utc);
        return Some((utc_dt.with_timezone(&Local), false));
    }
    if let Ok(ndt) = NaiveDateTime::parse_from_str(v, "%Y%m%dT%H%M%S") {
        let dt = Local.from_local_datetime(&ndt).earliest()?;
        return Some((dt, false));
    }
    None
}

pub fn parse_ics(raw: &str) -> Vec<CalendarEvent> {
    let mut events = Vec::new();
    let mut in_event = false;
    let mut uid = String::new();
    let mut summary = String::new();
    let mut location = String::new();
    let mut description = String::new();
    let mut start: Option<(DateTime<Local>, bool)> = None;
    let mut end: Option<DateTime<Local>> = None;

    for line in unfold_ics(raw) {
        let trimmed = line.trim();
        if trimmed.eq_ignore_ascii_case("BEGIN:VEVENT") {
            in_event = true;
            uid.clear();
            summary.clear();
            location.clear();
            description.clear();
            start = None;
            end = None;
            continue;
        }
        if trimmed.eq_ignore_ascii_case("END:VEVENT") {
            if in_event {
                if let Some((st, all_day)) = start.take() {
                    events.push(CalendarEvent {
                        uid: uid.clone(),
                        summary: if summary.is_empty() {
                            "(Untitled)".into()
                        } else {
                            summary.clone()
                        },
                        start: st,
                        end: end.take(),
                        all_day,
                        location: location.clone(),
                        description: description.clone(),
                    });
                }
            }
            in_event = false;
            continue;
        }
        if !in_event {
            continue;
        }
        let Some((key_part, val)) = trimmed.split_once(':') else {
            continue;
        };
        let prop = key_part
            .split(';')
            .next()
            .unwrap_or("")
            .to_ascii_uppercase();
        match prop.as_str() {
            "UID" => uid = unescape_ics_text(val),
            "SUMMARY" => summary = unescape_ics_text(val),
            "LOCATION" => location = unescape_ics_text(val),
            "DESCRIPTION" => description = unescape_ics_text(val),
            "DTSTART" => start = parse_ics_dt(val),
            "DTEND" => end = parse_ics_dt(val).map(|(dt, _)| dt),
            _ => {}
        }
    }
    events.sort_by_key(|e| e.start);
    events
}

pub fn filter_events(
    events: Vec<CalendarEvent>,
    range: CalendarRange,
    today: NaiveDate,
) -> Vec<CalendarEvent> {
    let (start_date, end_date) = match range {
        CalendarRange::Today => (today, today),
        CalendarRange::Tomorrow => {
            let t = today + Duration::days(1);
            (t, t)
        }
        CalendarRange::Week => (today, today + Duration::days(6)),
        CalendarRange::Days(n) => (today, today + Duration::days(n as i64)),
    };
    events
        .into_iter()
        .filter(|e| {
            let s = e.start.date_naive();
            let end_d = match e.end {
                Some(end_dt) if e.all_day => {
                    // RFC 5545 all-day DTEND is exclusive.
                    let d = end_dt.date_naive();
                    if d > s {
                        d - Duration::days(1)
                    } else {
                        d
                    }
                }
                Some(end_dt) => end_dt.date_naive(),
                None => s,
            };
            s <= end_date && end_d >= start_date
        })
        .collect()
}

pub fn format_events(events: &[CalendarEvent], use_24h: bool) -> String {
    if events.is_empty() {
        return "No events scheduled.".into();
    }
    let fmt = if use_24h { "%H:%M" } else { "%I:%M %p" };
    events
        .iter()
        .map(|e| {
            let time_str = if e.all_day {
                format!("{} (all day)", e.start.format("%a %b %-d"))
            } else {
                format!("{} {}", e.start.format("%a %b %-d"), e.start.format(fmt))
            };
            let loc = if e.location.is_empty() {
                String::new()
            } else {
                format!(" ({})", e.location)
            };
            let uid_part = if e.uid.is_empty() {
                String::new()
            } else {
                format!(" [uid: {}]", e.uid)
            };
            format!("- {time_str}: {}{loc}{uid_part}", e.summary)
        })
        .collect::<Vec<_>>()
        .join("\n")
}
