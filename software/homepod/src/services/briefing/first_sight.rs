//! First-sight briefing (#15): the short greeting the first time the camera sees you in a morning window.

use super::morning::wmo_description;
use crate::bus::Command;
use crate::services::{calendar, ServiceState};
use anyhow::Result;
use serde::Deserialize;
use std::sync::Arc;

/// When the first-sight morning briefing may run. Saved in `<data_dir>/state/briefing.toml`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, Deserialize)]
#[serde(default)]
pub struct FirstSightState {
    pub enabled: bool,
    /// "HH:MM", start of the morning window.
    pub window_start: String,
    /// "HH:MM", end of the morning window (not included).
    pub window_end: String,
    /// Day of the last briefing, "YYYY-MM-DD".
    pub last_date: Option<String>,
}

impl Default for FirstSightState {
    fn default() -> Self {
        Self {
            enabled: true,
            window_start: "07:00".into(),
            window_end: "11:00".into(),
            last_date: None,
        }
    }
}

/// "07:30" -> minutes after midnight.
pub fn parse_hm(text: &str) -> Option<u32> {
    let (h, m) = text.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// Is `minute_of_day` inside start..end? A window that crosses midnight works too.
pub fn in_window(minute_of_day: u32, start: u32, end: u32) -> bool {
    if start <= end {
        (start..end).contains(&minute_of_day)
    } else {
        minute_of_day >= start || minute_of_day < end
    }
}

pub struct FirstSight {
    path: std::path::PathBuf,
    inner: std::sync::Mutex<FirstSightState>,
}

impl FirstSight {
    pub fn new_in(data_dir: &std::path::Path) -> Self {
        let path = data_dir.join("state").join("briefing.toml");
        let state = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            path,
            inner: std::sync::Mutex::new(state),
        }
    }

    pub fn snapshot(&self) -> FirstSightState {
        self.inner.lock().unwrap().clone()
    }

    fn persist(&self, s: &FirstSightState) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&self.path, toml::to_string(s)?)?;
        Ok(())
    }

    pub fn configure(
        &self,
        enabled: Option<bool>,
        start: Option<&str>,
        end: Option<&str>,
    ) -> Result<FirstSightState> {
        let mut s = self.inner.lock().unwrap();
        if let Some(v) = start {
            anyhow::ensure!(parse_hm(v).is_some(), "Start must be a time like 07:00");
            s.window_start = v.trim().to_owned();
        }
        if let Some(v) = end {
            anyhow::ensure!(parse_hm(v).is_some(), "End must be a time like 11:00");
            s.window_end = v.trim().to_owned();
        }
        if let Some(v) = enabled {
            s.enabled = v;
        }
        self.persist(&s)?;
        Ok(s.clone())
    }

    /// True exactly once a day: the first time a known face is seen inside the morning window.
    pub fn claim(&self, now: chrono::DateTime<chrono::Local>) -> bool {
        use chrono::Timelike;
        let mut s = self.inner.lock().unwrap();
        let today = now.date_naive().to_string();
        let (Some(start), Some(end)) = (parse_hm(&s.window_start), parse_hm(&s.window_end)) else {
            return false;
        };
        if !s.enabled
            || s.last_date.as_deref() == Some(&today)
            || !in_window(now.hour() * 60 + now.minute(), start, end)
        {
            return false;
        }
        s.last_date = Some(today);
        let _ = self.persist(&s);
        true
    }
}

/// The briefing text: greeting, weather, first event, top tasks. Kept under about 55 words so it
/// is spoken in well under 25 seconds.
pub fn compose_first_sight(
    name: &str,
    weather: Option<&str>,
    first_event: Option<&str>,
    tasks: &[String],
) -> String {
    const MAX_WORDS: usize = 55;
    let short = |t: &str| t.split_whitespace().take(7).collect::<Vec<_>>().join(" ");
    let mut parts = vec![if name.trim().is_empty() {
        "Good morning.".to_owned()
    } else {
        format!("Good morning, {}.", name.trim())
    }];
    if let Some(w) = weather {
        parts.push(w.to_owned());
    }
    parts.push(match first_event {
        Some(e) => format!("Your first event is {e}."),
        None => "Your calendar is clear today.".to_owned(),
    });
    let words = |p: &[String]| {
        p.iter()
            .map(|s| s.split_whitespace().count())
            .sum::<usize>()
    };
    let mut top: Vec<String> = tasks.iter().take(3).map(|t| short(t)).collect();
    while !top.is_empty() {
        let line = format!(
            "Top task{}: {}.",
            if top.len() == 1 { "" } else { "s" },
            top.join(", ")
        );
        if words(&parts) + line.split_whitespace().count() <= MAX_WORDS {
            parts.push(line);
            break;
        }
        top.pop();
    }
    parts.join(" ")
}

async fn fetch_weather_short(
    http: &reqwest::Client,
    lat: f64,
    lon: f64,
    city: &str,
    fahrenheit: bool,
) -> Result<String> {
    let unit = if fahrenheit { "fahrenheit" } else { "celsius" };
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}&current=temperature_2m,weather_code&daily=temperature_2m_max&temperature_unit={unit}&timezone=auto&forecast_days=1"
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
    let hi = v["daily"]["temperature_2m_max"][0]
        .as_f64()
        .unwrap_or(cur as f64)
        .round() as i64;
    let cond = wmo_description(v["current"]["weather_code"].as_i64().unwrap_or(0));
    Ok(format!(
        "It's {cur} degrees and {cond} in {city}, with a high of {hi}."
    ))
}

/// Speak the short first-sight briefing for `name`.
pub async fn run_first_sight(state: &Arc<ServiceState>, name: &str) -> String {
    let ui = state.settings.snapshot().ui;
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .build()
        .unwrap_or_default();
    let weather = fetch_weather_short(&http, ui.lat, ui.lon, &ui.city, ui.fahrenheit)
        .await
        .ok();
    let first_event = calendar::fetch_events(&state.config, calendar::CalendarRange::Today)
        .await
        .ok()
        .and_then(|events| events.into_iter().find(|e| !e.all_day))
        .map(|e| {
            format!(
                "{} at {}",
                e.summary,
                e.start
                    .format(if ui.use_24h { "%H:%M" } else { "%-I:%M %p" })
            )
        });
    let tasks = crate::services::agenda::tasks(state, 3);
    let mut text = compose_first_sight(name, weather.as_deref(), first_event.as_deref(), &tasks);
    if let Some(sleep) = crate::services::radar::last_sleep_sentence(
        &state.data_dir,
        chrono::Local::now().date_naive(),
    ) {
        text.push(' ');
        text.push_str(&sleep);
    }
    state.bus.send(Command::Speak(text.clone()));
    text
}

#[cfg(test)]
mod first_sight_tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn fires_once_a_day_and_only_in_the_window() {
        let dir = std::env::temp_dir().join(format!("homepod-firstsight-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let fs = FirstSight::new_in(&dir);
        let at = |d: u32, h: u32, m: u32| {
            chrono::Local
                .with_ymd_and_hms(2026, 12, d, h, m, 0)
                .unwrap()
        };

        assert!(!fs.claim(at(8, 6, 59)), "too early");
        assert!(!fs.claim(at(8, 11, 0)), "window end is not included");
        assert!(fs.claim(at(8, 7, 0)));
        assert!(!fs.claim(at(8, 9, 30)), "only the first sight of the day");
        assert!(fs.claim(at(9, 10, 59)));

        // Saved across a restart, and the window can be changed.
        let again = FirstSight::new_in(&dir);
        assert_eq!(again.snapshot().last_date.as_deref(), Some("2026-12-09"));
        assert!(again.configure(None, Some("25:00"), None).is_err());
        again
            .configure(Some(true), Some("05:30"), Some("06:30"))
            .unwrap();
        assert!(again.claim(at(10, 5, 45)));
        again.configure(Some(false), None, None).unwrap();
        assert!(!again.claim(at(11, 5, 45)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn windows_and_times() {
        assert_eq!(parse_hm("07:05"), Some(425));
        assert_eq!(parse_hm("7"), None);
        assert!(in_window(23 * 60, 22 * 60, 6 * 60));
        assert!(!in_window(12 * 60, 22 * 60, 6 * 60));
    }

    #[test]
    fn briefing_is_short_enough_to_speak_in_25_seconds() {
        let long_task =
            "Finish the very long quarterly report with all the extra appendices and charts"
                .to_string();
        let tasks = vec![long_task.clone(), long_task.clone(), long_task];
        let weather = "It's 4 degrees and partly cloudy in Prague, with a high of 7.";
        let text = compose_first_sight(
            "Daniel",
            Some(weather),
            Some("Standup with the hardware team at 09:30"),
            &tasks,
        );
        assert!(text.starts_with("Good morning, Daniel. It's 4 degrees"));
        assert!(text.contains("Your first event is Standup"));
        assert!(text.contains("Top task"));
        assert!(
            text.split_whitespace().count() <= 55,
            "{} words",
            text.split_whitespace().count()
        );

        let bare = compose_first_sight("", None, None, &[]);
        assert_eq!(bare, "Good morning. Your calendar is clear today.");
    }
}
