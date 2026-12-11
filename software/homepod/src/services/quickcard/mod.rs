//! Instant calculator, unit and time-zone card. Pure text in, card out: no `eval`, no shell, no network.
//!
//! * arithmetic with precedence, parentheses, `^`, `sqrt()`, and percentages ("15% of 80", "80 + 15%", "200 - 10%")
//! * conversions for length, mass, temperature, volume, speed and data ("5 miles to km", "72 f in c", "2 gb to mb")
//! * time zones between named cities and zones ("time in Tokyo", "3pm in New York to Madrid"). There is no
//!   tz database in the build; a table of common zones carries the EU, US, Australian and New Zealand daylight
//!   saving rules. Limitation: other places with unusual rules (Egypt, Iran, Israel, Chile, ...) are not included.
//!
//! Output is a [`Card`] (`title` plus `lines`), shown as `Event::QuickCard` and read out by the `quick_calc` tool.

mod arithmetic;
mod clock;
mod units;
mod zones;

use anyhow::{bail, Result};
use chrono::{DateTime, Utc};

use arithmetic::calc;
use clock::try_time;
use units::try_units;
#[cfg(test)]
use zones::{offset_minutes, Dst};

/// A finished answer: a heading and the lines shown below it.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub title: String,
    pub lines: Vec<String>,
}

/// Answer one question. `now` is only used by the time-zone part.
pub fn evaluate(input: &str, now: DateTime<Utc>) -> Result<Card> {
    let text = input.trim();
    if text.is_empty() || text.chars().count() > 200 {
        bail!("Ask me something short like \"15% of 80\", \"5 miles to km\" or \"time in Tokyo\"");
    }
    let q = normalize(text);
    if let Some(r) = try_time(&q, now) {
        return r;
    }
    if let Some(r) = try_units(&q) {
        return r;
    }
    let v = calc(&q).map_err(|e| anyhow::anyhow!("I could not work that out: {e}"))?;
    Ok(Card {
        title: "Calculation".into(),
        lines: vec![format!("{} = {}", shown(&q), fmt(v))],
    })
}

fn normalize(s: &str) -> String {
    let mut q = s
        .to_lowercase()
        .replace(['?', '!'], "")
        .replace('\u{a0}', " ");
    for p in [
        "what is ",
        "what's ",
        "whats ",
        "how much is ",
        "how many is ",
        "calculate ",
        "compute ",
        "convert ",
        "please ",
        "tell me ",
        "what are ",
    ] {
        if let Some(rest) = q.trim_start().strip_prefix(p) {
            q = rest.to_owned();
        }
    }
    q.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn shown(q: &str) -> String {
    q.trim_end_matches('.').to_owned()
}

/// 7 significant digits, trailing zeros removed.
pub fn fmt(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    let a = v.abs();
    if !(1e-6..1e15).contains(&a) {
        return format!("{v:.6e}");
    }
    let digits = a.log10().floor() as i32 + 1;
    let decimals = (7 - digits).clamp(0, 9) as usize;
    let s = format!("{v:.decimals$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        s
    }
}

#[cfg(test)]
mod tests;
