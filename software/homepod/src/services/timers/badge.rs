//! The morning badge: a short line about deliveries, packages or flights found in today's reminders.

use chrono::NaiveDate;

use super::ReminderItem;

/// Scan today's unfired reminders for delivery / package / flight keywords (EN + CS)
/// and return a concise morning badge string if any match.
pub fn morning_badge_for_reminders(reminders: &[ReminderItem], today: NaiveDate) -> Option<String> {
    let mut matches: Vec<&ReminderItem> = Vec::new();
    let mut has_flight = false;

    for r in reminders {
        if r.fired || !r.trigger.is_time() || r.at.date_naive() != today {
            continue;
        }
        let low = r.text.to_lowercase();
        let flight_hit = has_any_substring(&low, &["flight", "airline", "boarding"])
            || has_whole_word(&low, "let");
        let pkg_hit = has_any_substring(
            &low,
            &[
                "delivery",
                "package",
                "parcel",
                "balík",
                "balik",
                "zásilka",
                "zasilka",
                "zásilkovna",
                "zasilkovna",
                "dhl",
                "dpd",
                "ppl",
            ],
        );
        if flight_hit || pkg_hit {
            if flight_hit {
                has_flight = true;
            }
            matches.push(r);
        }
    }

    if matches.is_empty() {
        return None;
    }
    if matches.len() == 1 {
        let icon = if has_flight { "✈" } else { "📦" };
        Some(format!("{icon} {}", matches[0].text))
    } else {
        let icon = if has_flight { "✈" } else { "📦" };
        Some(format!(
            "{icon} {} today ({})",
            matches[0].text,
            matches.len()
        ))
    }
}

fn has_any_substring(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

fn has_whole_word(haystack: &str, word: &str) -> bool {
    haystack
        .split(|c: char| !c.is_alphanumeric())
        .any(|tok| tok == word)
}
