//! Text and number formatting for the slides: durations, times, prices, sparklines and colours.

use chrono::Datelike;
use chrono::TimeZone;
use chrono::{DateTime, Local};
use slint::{ModelRc, VecModel};

/// "850 ms", "42 s", "4m 12s", "1h 03m".
pub fn format_job_duration(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0 => format!("{ms} ms"),
        1..=59 => format!("{s} s"),
        60..=3599 => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{}h {:02}m", s / 3600, (s % 3600) / 60),
    }
}

/// "14:02" today, "Yesterday", "Mon" within a week, else "Dec 3".
pub fn format_when(at: DateTime<Local>, now: DateTime<Local>) -> String {
    let days = (now.date_naive() - at.date_naive()).num_days();
    match days {
        ..=0 => at.format("%H:%M").to_string(),
        1 => format!("Yesterday {}", at.format("%H:%M")),
        2..=6 => at.format("%a %H:%M").to_string(),
        _ if at.year() == now.year() => at.format("%b %-d").to_string(),
        _ => at.format("%b %-d, %Y").to_string(),
    }
}

/// Path commands of a sparkline in a 100x30 viewbox (2 units of margin). Flat data = a middle line.
pub fn spark_path(values: &[f32]) -> String {
    let v: Vec<f32> = values.iter().copied().filter(|x| x.is_finite()).collect();
    if v.len() < 2 {
        return String::new();
    }
    let (lo, hi) = v
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), &x| (lo.min(x), hi.max(x)));
    let span = hi - lo;
    let step = 100.0 / (v.len() - 1) as f32;
    let mut out = String::new();
    for (i, x) in v.iter().enumerate() {
        let y = if span <= f32::EPSILON * hi.abs().max(1.0) {
            15.0
        } else {
            28.0 - (x - lo) / span * 26.0
        };
        out.push_str(if i == 0 { "M " } else { " L " });
        out.push_str(&format!("{:.1} {:.1}", i as f32 * step, y));
    }
    out
}

/// Digits with thousands separators: 68412.3 -> "68,412".
fn group(int_part: u64) -> String {
    let s = int_part.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Price text: big numbers without cents ("68,412"), normal ones with two decimals ("181.50"),
/// small ones and FX rates with four ("1.0612").
pub fn format_price(p: f64, fx: bool) -> String {
    if !p.is_finite() {
        return "--".into();
    }
    let decimals = if fx || p < 1.0 {
        4
    } else if p >= 10_000.0 {
        0
    } else {
        2
    };
    let text = format!("{:.*}", decimals, p.abs());
    let (int, frac) = text.split_once('.').unwrap_or((&text, ""));
    let int = group(int.parse().unwrap_or(0));
    let sign = if p < 0.0 { "-" } else { "" };
    if frac.is_empty() {
        format!("{sign}{int}")
    } else {
        format!("{sign}{int}.{frac}")
    }
}

/// "+1.24%", "-0.53%", "0.00%".
pub fn format_change(pct: f64) -> String {
    if pct.abs() < 0.005 {
        "0.00%".into()
    } else {
        format!("{:+.2}%", pct)
    }
}

/// `#rrggbb` -> colour (fallback: the accent).
pub fn hex_color(s: &str) -> slint::Color {
    let h = s.trim().trim_start_matches('#');
    if h.len() == 6 {
        if let Ok(v) = u32::from_str_radix(h, 16) {
            return slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8);
        }
    }
    slint::Color::from_rgb_u8(0xd9, 0x9b, 0x5e)
}

pub(super) fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

pub(super) fn when_unix(at: i64, now: DateTime<Local>) -> String {
    Local
        .timestamp_opt(at, 0)
        .single()
        .map(|t| format_when(t, now))
        .unwrap_or_default()
}
