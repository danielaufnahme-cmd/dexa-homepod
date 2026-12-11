//! RFC 5545 serialisation of one event (VCALENDAR / VEVENT).

use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};

/// Serialize a valid RFC 5545 VCALENDAR / VEVENT string.
pub fn format_vevent_ics(
    uid: &str,
    summary: &str,
    start_iso: &str,
    end_iso: Option<&str>,
    location: &str,
    description: &str,
) -> Result<String> {
    let clean_summary = summary.trim();
    anyhow::ensure!(!clean_summary.is_empty(), "Event title cannot be empty");
    let clean_uid = uid.trim();
    anyhow::ensure!(!clean_uid.is_empty(), "Event UID cannot be empty");

    let (dtstart_line, dtend_line) = format_start_end_lines(start_iso, end_iso)?;
    let dtstamp = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();

    let mut lines = vec![
        "BEGIN:VCALENDAR".to_string(),
        "VERSION:2.0".to_string(),
        "PRODID:-//Dexa//HomePod//EN".to_string(),
        "BEGIN:VEVENT".to_string(),
        fold_ics_line(&format!("UID:{}", escape_ics_text(clean_uid))),
        format!("DTSTAMP:{dtstamp}"),
        dtstart_line,
        dtend_line,
        fold_ics_line(&format!("SUMMARY:{}", escape_ics_text(clean_summary))),
    ];

    if !location.trim().is_empty() {
        lines.push(fold_ics_line(&format!(
            "LOCATION:{}",
            escape_ics_text(location.trim())
        )));
    }
    if !description.trim().is_empty() {
        lines.push(fold_ics_line(&format!(
            "DESCRIPTION:{}",
            escape_ics_text(description.trim())
        )));
    }
    lines.push("END:VEVENT".to_string());
    lines.push("END:VCALENDAR".to_string());

    let mut out = lines.join("\r\n");
    out.push_str("\r\n");
    Ok(out)
}

pub(super) fn format_start_end_lines(
    start_iso: &str,
    end_iso: Option<&str>,
) -> Result<(String, String)> {
    let s = start_iso.trim();
    if let Ok(start_d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        let parsed_end = end_iso
            .map(str::trim)
            .filter(|e| !e.is_empty())
            .and_then(|e| {
                NaiveDate::parse_from_str(e, "%Y-%m-%d")
                    .ok()
                    .or_else(|| parse_datetime_utc(e).ok().map(|dt| dt.date_naive()))
            });
        let end_d = match parsed_end {
            Some(d) if d > start_d => d,
            _ => start_d + Duration::days(1),
        };
        return Ok((
            format!("DTSTART;VALUE=DATE:{}", start_d.format("%Y%m%d")),
            format!("DTEND;VALUE=DATE:{}", end_d.format("%Y%m%d")),
        ));
    }

    let start_utc = parse_datetime_utc(s).with_context(|| {
        format!("Invalid start_iso '{s}' (expected RFC3339, YYYY-MM-DDTHH:MM, or YYYY-MM-DD)")
    })?;
    let end_utc = match end_iso.map(str::trim).filter(|e| !e.is_empty()) {
        Some(e) => parse_datetime_utc(e).with_context(|| format!("Invalid end_iso '{e}'"))?,
        None => start_utc + Duration::hours(1),
    };
    let end_utc = if end_utc <= start_utc {
        start_utc + Duration::hours(1)
    } else {
        end_utc
    };
    Ok((
        format!("DTSTART:{}", start_utc.format("%Y%m%dT%H%M%SZ")),
        format!("DTEND:{}", end_utc.format("%Y%m%dT%H%M%SZ")),
    ))
}

pub(super) fn parse_datetime_utc(s: &str) -> Result<DateTime<Utc>> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Ok(dt.with_timezone(&Utc));
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(s, fmt) {
            if let Some(ldt) = Local.from_local_datetime(&ndt).earliest() {
                return Ok(ldt.with_timezone(&Utc));
            }
        }
    }
    anyhow::bail!("Cannot parse datetime '{s}'")
}

pub(super) fn escape_ics_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            _ => out.push(c),
        }
    }
    out
}

pub(super) fn fold_ics_line(line: &str) -> String {
    if line.len() <= 75 {
        return line.to_string();
    }
    let mut out = String::with_capacity(line.len() + 8);
    let mut rest = line;
    let mut first = true;
    while !rest.is_empty() {
        let limit = if first { 75 } else { 74 };
        let mut split = rest.len().min(limit);
        while split > 0 && !rest.is_char_boundary(split) {
            split -= 1;
        }
        if split == 0 {
            split = rest
                .chars()
                .next()
                .map(|c| c.len_utf8())
                .unwrap_or(rest.len());
        }
        if !first {
            out.push_str("\r\n ");
        }
        out.push_str(&rest[..split]);
        rest = &rest[split..];
        first = false;
    }
    out
}
