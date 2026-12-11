//! The morning briefing: weather, today's calendar, RSS headlines and the spoken summary.

use crate::bus::Command;
use crate::services::{calendar, ServiceState};
use anyhow::Result;
use serde::Deserialize;
use std::sync::Arc;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct BriefingConfig {
    pub rss_urls: Vec<String>,
    pub morning_playlist: String,
    pub max_headlines: usize,
}

impl Default for BriefingConfig {
    fn default() -> Self {
        Self {
            rss_urls: vec!["https://feeds.bbci.co.uk/news/world/rss.xml".into()],
            morning_playlist: String::new(),
            max_headlines: 3,
        }
    }
}

pub async fn run_morning_briefing(state: &Arc<ServiceState>, start_music: bool) -> Result<String> {
    let cfg: BriefingConfig = state.config.section("briefing");
    let settings = state.settings.snapshot();
    let ui = settings.ui;

    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()?;

    let weather_line = fetch_weather_summary(&http, ui.lat, ui.lon, &ui.city, ui.fahrenheit)
        .await
        .unwrap_or_else(|_| format!("Weather in {} is currently unavailable.", ui.city));

    let calendar_line =
        match calendar::fetch_events(&state.config, calendar::CalendarRange::Today).await {
            Ok(events) if !events.is_empty() => {
                let count = events.len();
                let top: Vec<String> = events
                    .iter()
                    .take(3)
                    .map(|e| {
                        if e.all_day {
                            e.summary.clone()
                        } else {
                            let fmt = if ui.use_24h { "%H:%M" } else { "%I:%M %p" };
                            format!("{} at {}", e.summary, e.start.format(fmt))
                        }
                    })
                    .collect();
                format!(
                    "You have {count} event{} today: {}.",
                    if count == 1 { "" } else { "s" },
                    top.join(", ")
                )
            }
            Ok(_) => "Your calendar is clear today.".into(),
            Err(_) => String::new(),
        };

    let mut headlines = Vec::new();
    let max_h = cfg.max_headlines.clamp(1, 5);
    for url in &cfg.rss_urls {
        if headlines.len() >= max_h {
            break;
        }
        if let Ok(resp) = http.get(url).send().await {
            if let Ok(xml) = resp.text().await {
                for h in extract_rss_titles(&xml, max_h - headlines.len()) {
                    headlines.push(h);
                }
            }
        }
    }

    let mut parts = vec![format!("Good morning! {weather_line}")];
    if !calendar_line.is_empty() {
        parts.push(calendar_line);
    }
    let birthday_line = state
        .daily
        .birthdays
        .briefing_line(chrono::Local::now().date_naive());
    if !birthday_line.is_empty() {
        parts.push(birthday_line);
    }
    if !headlines.is_empty() {
        parts.push(format!("Top headlines: {}.", headlines.join(". ")));
    }
    let summary = parts.join(" ");
    state.bus.send(Command::Speak(summary.clone()));

    if start_music {
        let playlist = if cfg.morning_playlist.trim().is_empty() {
            "morning chill music"
        } else {
            cfg.morning_playlist.trim()
        };
        let _ = state.music.play_query(playlist, false).await;
    }

    Ok(summary)
}

async fn fetch_weather_summary(
    http: &reqwest::Client,
    lat: f64,
    lon: f64,
    city: &str,
    fahrenheit: bool,
) -> Result<String> {
    let unit = if fahrenheit { "fahrenheit" } else { "celsius" };
    let unit_sym = if fahrenheit { "°F" } else { "°C" };
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}&current=temperature_2m,weather_code&daily=temperature_2m_max,temperature_2m_min,precipitation_probability_max&temperature_unit={unit}&timezone=auto&forecast_days=1"
    );
    let v: serde_json::Value = http
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let cur = v["current"]["temperature_2m"]
        .as_f64()
        .unwrap_or(0.0)
        .round() as i64;
    let code = v["current"]["weather_code"].as_i64().unwrap_or(0);
    let hi = v["daily"]["temperature_2m_max"][0]
        .as_f64()
        .unwrap_or(cur as f64)
        .round() as i64;
    let lo = v["daily"]["temperature_2m_min"][0]
        .as_f64()
        .unwrap_or(cur as f64)
        .round() as i64;
    let rain = v["daily"]["precipitation_probability_max"][0]
        .as_i64()
        .unwrap_or(0);
    let cond = wmo_description(code);
    Ok(format!(
        "In {city}, it's {cur}{unit_sym} and {cond}, with a high of {hi}{unit_sym}, a low of {lo}{unit_sym}, and {rain}% chance of rain."
    ))
}

pub(super) fn wmo_description(code: i64) -> &'static str {
    match code {
        0 => "clear",
        1..=3 => "partly cloudy",
        45 | 48 => "foggy",
        51..=57 => "drizzling",
        61..=67 | 80..=82 => "rainy",
        71..=77 | 85 | 86 => "snowy",
        95..=99 => "stormy",
        _ => "cloudy",
    }
}

/// Pure-Rust RSS/Atom `<title>` extraction from items/entries (skips channel/feed title).
pub fn extract_rss_titles(xml: &str, limit: usize) -> Vec<String> {
    let mut titles = Vec::new();
    let mut pos = 0usize;
    let lower = xml.to_ascii_lowercase();

    while titles.len() < limit {
        let item_start = lower[pos..]
            .find("<item")
            .or_else(|| lower[pos..].find("<entry"));
        let Some(rel_item) = item_start else { break };
        pos += rel_item;

        let item_end = lower[pos..]
            .find("</item>")
            .or_else(|| lower[pos..].find("</entry>"))
            .unwrap_or(xml.len() - pos);
        let block = &xml[pos..pos + item_end];
        let block_lower = &lower[pos..pos + item_end];

        if let Some(t_open) = block_lower.find("<title") {
            if let Some(gt) = block[t_open..].find('>') {
                let inner_start = t_open + gt + 1;
                if let Some(t_close) = block_lower[inner_start..].find("</title>") {
                    let raw = &block[inner_start..inner_start + t_close];
                    let clean = clean_xml_text(raw);
                    if !clean.is_empty() {
                        titles.push(clean);
                    }
                }
            }
        }
        pos += item_end.max(1);
    }
    titles
}

fn clean_xml_text(raw: &str) -> String {
    let s = raw.trim();
    let s = s
        .strip_prefix("<![CDATA[")
        .and_then(|x| x.strip_suffix("]]>"))
        .unwrap_or(s);
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_rss_and_atom_titles() {
        let rss = r#"
        <rss><channel>
          <title>BBC World</title>
          <item><title><![CDATA[Storm &amp; Rain Forecast]]></title></item>
          <item><title>Second Headline Here</title></item>
          <item><title>Third Headline</title></item>
        </channel></rss>"#;
        let titles = extract_rss_titles(rss, 2);
        assert_eq!(
            titles,
            vec!["Storm & Rain Forecast", "Second Headline Here"]
        );
    }
}
