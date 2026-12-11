//! "Time in Tokyo" and "3pm in New York to Madrid" questions of the quick card.

use super::zones::{local_in, to_utc, utc_label, zone};
use super::Card;
use anyhow::Result;
use chrono::{DateTime, NaiveTime, Utc};

/// "3pm", "3:30 pm", "15:30", "noon", "midnight" at the start of `s`: (hour, minute, rest).
pub(super) fn parse_clock(s: &str) -> Option<(u32, u32, &str)> {
    let s = s.trim_start();
    for (w, h) in [("noon", 12), ("midnight", 0)] {
        if let Some(r) = s.strip_prefix(w) {
            return Some((h, 0, r));
        }
    }
    let d1 = s.find(|c: char| !c.is_ascii_digit())?;
    if d1 == 0 || d1 > 2 {
        return None;
    }
    let mut h: u32 = s[..d1].parse().ok()?;
    let mut rest = &s[d1..];
    let mut m = 0;
    if let Some(r) = rest.strip_prefix(':') {
        let d2 = r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len());
        if d2 != 2 {
            return None;
        }
        m = r[..2].parse().ok()?;
        rest = &r[2..];
    }
    let r2 = rest.trim_start();
    let (ampm, rest) = if let Some(r) = r2.strip_prefix("am").or_else(|| r2.strip_prefix("a.m.")) {
        (Some(false), r)
    } else if let Some(r) = r2.strip_prefix("pm").or_else(|| r2.strip_prefix("p.m.")) {
        (Some(true), r)
    } else {
        (None, rest)
    };
    match ampm {
        Some(pm) => {
            if !(1..=12).contains(&h) {
                return None;
            }
            h = (h % 12) + if pm { 12 } else { 0 };
        }
        None if d1 <= 2 && !s[d1..].starts_with(':') => return None, // a bare number is not a time
        None => {}
    }
    (h < 24 && m < 60).then_some((h, m, rest))
}

pub(super) fn try_time(q: &str, now: DateTime<Utc>) -> Option<Result<Card>> {
    // "time in tokyo", "what time is it in tokyo", "current time in new york"
    if !q.chars().any(|c| c.is_ascii_digit()) && q.contains("time") {
        let name = q
            .rfind(" in ")
            .map(|i| &q[i + 4..])
            .or_else(|| q.strip_prefix("time ").map(|r| r.trim_start_matches("in ")))?;
        let name = name
            .trim()
            .trim_end_matches(" now")
            .trim_end_matches(" right now");
        let zn = zone(name)?;
        let local = local_in(zn, now);
        return Some(Ok(Card {
            title: format!("Time in {}", zn.display),
            lines: vec![
                local.format("%H:%M, %A %-d %B").to_string(),
                utc_label(zn, now),
            ],
        }));
    }
    // "3pm in new york to madrid", "15:30 london in tokyo", "10 am berlin to tokyo"
    let (h, m, rest) = parse_clock(q)?;
    let rest = rest
        .trim()
        .trim_start_matches("in ")
        .trim_start_matches("at ")
        .trim_start_matches("from ")
        .trim();
    let (a, b) = [" to ", " in ", " into "]
        .iter()
        .find_map(|sep| rest.find(sep).map(|i| (&rest[..i], &rest[i + sep.len()..])))?;
    let (za, zb) = (zone(a)?, zone(b)?);
    let local_a = local_in(za, now)
        .date()
        .and_time(NaiveTime::from_hms_opt(h, m, 0)?);
    let utc = to_utc(za, local_a);
    let local_b = local_in(zb, utc);
    let day = (local_b.date() - local_a.date()).num_days();
    let note = match day {
        0 => String::new(),
        1 => " (next day)".into(),
        -1 => " (previous day)".into(),
        n => format!(" ({n:+} days)"),
    };
    Some(Ok(Card {
        title: format!("{} to {}", za.display, zb.display),
        lines: vec![
            format!(
                "{:02}:{:02} in {} = {}{} in {}",
                h,
                m,
                za.display,
                local_b.format("%H:%M"),
                note,
                zb.display
            ),
            format!(
                "{} {} / {} {}",
                za.display,
                utc_label(za, utc),
                zb.display,
                utc_label(zb, utc)
            ),
        ],
    }))
}
