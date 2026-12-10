//! Open-Meteo weather polling and WMO code formatting (no API key required).

use std::time::Duration;

use anyhow::{Context, Result};
use serde::Deserialize;
use slint::Weak;
use tokio::sync::watch;

use crate::bus::UiSettings;

use super::{ForecastDay, HourRow, MainWindow, Pack};
use slint::ComponentHandle;

/// Days shown on the forecast home card.
pub const FORECAST_DAYS: usize = 5;

/// Columns of the hourly strip on the weather slide (every `HOUR_STEP` hours from now).
pub const HOURLY_COLUMNS: usize = 8;
pub const HOUR_STEP: usize = 3;

/// One column of the hourly strip.
#[derive(Debug, Clone, PartialEq)]
pub struct HourEntry {
    /// Hour of day 0..=23 (None = the "Now" column).
    pub hour: Option<u32>,
    pub icon_kind: i32,
    pub temp_text: String,
    /// "40%" when rain is likely (20 % or more), else "".
    pub rain_text: String,
}

/// One day of the 5-day forecast card.
#[derive(Debug, Clone, PartialEq)]
pub struct ForecastEntry {
    /// "Today", then "Tue", "Wed", …
    pub day: String,
    pub icon_kind: i32,
    pub hi_text: String,
    pub lo_text: String,
}

/// `[weather]` section in config.toml.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct WeatherConfig {
    pub city: String,
    pub lat: f64,
    pub lon: f64,
    pub fahrenheit: bool,
    pub use_24h: bool,
}

impl Default for WeatherConfig {
    fn default() -> Self {
        let d = UiSettings::default();
        Self {
            city: d.city,
            lat: d.lat,
            lon: d.lon,
            fahrenheit: d.fahrenheit,
            use_24h: d.use_24h,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WeatherSnapshot {
    pub temp_text: String,
    pub condition: String,
    pub hilo_text: String,
    pub city: String,
    pub icon_kind: i32,
    /// Up to `FORECAST_DAYS` daily entries, today first (empty if the service sent none).
    pub forecast: Vec<ForecastEntry>,
    pub is_day: bool,
    /// Weather slide extras ("" when the answer had none).
    pub feels_text: String,
    pub humidity_text: String,
    pub wind_text: String,
    pub hours: Vec<HourEntry>,
}

/// Icon codes matching `WeatherIcon` in `ui/clock.slint`:
/// 0 clear-day, 1 clear-night, 2 partly-cloudy, 3 cloudy, 4 fog, 5 rain, 6 snow, 7 storm.
pub fn wmo_info(code: i32, is_day: bool) -> (&'static str, i32) {
    match code {
        0 => ("Clear", if is_day { 0 } else { 1 }),
        1 => ("Mostly clear", if is_day { 2 } else { 1 }),
        2 => ("Partly cloudy", 2),
        3 => ("Overcast", 3),
        45 | 48 => ("Fog", 4),
        51 | 53 | 55 => ("Drizzle", 5),
        56 | 57 => ("Freezing drizzle", 5),
        61 | 63 | 65 => ("Rain", 5),
        66 | 67 => ("Freezing rain", 5),
        71 | 73 | 75 | 77 => ("Snow", 6),
        80 | 81 | 82 => ("Showers", 5),
        85 | 86 => ("Snow showers", 6),
        95 | 96 | 99 => ("Thunderstorm", 7),
        _ => ("Cloudy", 3),
    }
}

fn norm_zero(v: f64) -> f64 {
    let r = v.round();
    if r == 0.0 {
        0.0
    } else {
        r
    }
}

pub fn format_temp(temp: f64, fahrenheit: bool) -> String {
    let unit = if fahrenheit { "F" } else { "C" };
    format!("{:.0}°{}", norm_zero(temp), unit)
}

pub fn format_hilo(hi: f64, lo: f64) -> String {
    format!("H {:.0}° · L {:.0}°", norm_zero(hi), norm_zero(lo))
}

pub fn build_forecast_url(lat: f64, lon: f64, fahrenheit: bool) -> String {
    let unit = if fahrenheit { "fahrenheit" } else { "celsius" };
    let wind = if fahrenheit { "mph" } else { "kmh" };
    format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}\
         &current=temperature_2m,weather_code,is_day,apparent_temperature,relative_humidity_2m,wind_speed_10m\
         &hourly=temperature_2m,weather_code,precipitation_probability,is_day\
         &daily=weather_code,temperature_2m_max,temperature_2m_min\
         &temperature_unit={unit}&wind_speed_unit={wind}&timezone=auto&forecast_days={FORECAST_DAYS}&forecast_hours=24"
    )
}

#[derive(Deserialize)]
struct OpenMeteoResponse {
    current: OpenMeteoCurrent,
    #[serde(default)]
    daily: Option<OpenMeteoDaily>,
    #[serde(default)]
    hourly: Option<OpenMeteoHourly>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct OpenMeteoHourly {
    time: Vec<String>,
    temperature_2m: Vec<Option<f64>>,
    weather_code: Vec<Option<i32>>,
    precipitation_probability: Vec<Option<f64>>,
    is_day: Vec<Option<i32>>,
}

#[derive(Deserialize)]
struct OpenMeteoCurrent {
    temperature_2m: f64,
    weather_code: i32,
    #[serde(default = "default_is_day")]
    is_day: i32,
    #[serde(default)]
    apparent_temperature: Option<f64>,
    #[serde(default)]
    relative_humidity_2m: Option<f64>,
    #[serde(default)]
    wind_speed_10m: Option<f64>,
}

fn default_is_day() -> i32 {
    1
}

#[derive(Deserialize)]
struct OpenMeteoDaily {
    #[serde(default)]
    time: Vec<String>,
    #[serde(default)]
    weather_code: Vec<i32>,
    #[serde(default)]
    temperature_2m_max: Vec<f64>,
    #[serde(default)]
    temperature_2m_min: Vec<f64>,
}

pub fn parse_open_meteo(json: &str, city: &str, fahrenheit: bool) -> Result<WeatherSnapshot> {
    let parsed: OpenMeteoResponse =
        serde_json::from_str(json).context("parse open-meteo response")?;
    let is_day = parsed.current.is_day != 0;
    let (condition, icon_kind) = wmo_info(parsed.current.weather_code, is_day);
    let temp_text = format_temp(parsed.current.temperature_2m, fahrenheit);
    let hilo_text = parsed
        .daily
        .as_ref()
        .and_then(|d| {
            let hi = *d.temperature_2m_max.first()?;
            let lo = *d.temperature_2m_min.first()?;
            Some(format_hilo(hi, lo))
        })
        .unwrap_or_default();
    let forecast = parsed
        .daily
        .as_ref()
        .map(build_forecast)
        .unwrap_or_default();
    let c = &parsed.current;

    Ok(WeatherSnapshot {
        temp_text,
        condition: condition.to_string(),
        hilo_text,
        city: city.to_string(),
        icon_kind,
        forecast,
        is_day,
        feels_text: c
            .apparent_temperature
            .map(|t| format!("{:.0}°", norm_zero(t)))
            .unwrap_or_default(),
        humidity_text: c
            .relative_humidity_2m
            .map(|h| format!("{:.0}%", h.clamp(0.0, 100.0)))
            .unwrap_or_default(),
        wind_text: c
            .wind_speed_10m
            .map(|v| {
                format!(
                    "{:.0} {}",
                    v.max(0.0),
                    if fahrenheit { "mph" } else { "km/h" }
                )
            })
            .unwrap_or_default(),
        hours: parsed.hourly.as_ref().map(build_hours).unwrap_or_default(),
    })
}

/// Every `HOUR_STEP`th hour of the next day; the first column is "Now".
fn build_hours(h: &OpenMeteoHourly) -> Vec<HourEntry> {
    (0..h.time.len())
        .step_by(HOUR_STEP)
        .filter_map(|i| {
            let temp = (*h.temperature_2m.get(i)?)?;
            let code = h.weather_code.get(i).copied().flatten().unwrap_or(3);
            let day = h.is_day.get(i).copied().flatten().unwrap_or(1) != 0;
            let hour = h.time[i]
                .split_once('T')
                .and_then(|(_, t)| t.get(..2))
                .and_then(|hh| hh.parse().ok());
            let rain = h
                .precipitation_probability
                .get(i)
                .copied()
                .flatten()
                .unwrap_or(0.0);
            Some(HourEntry {
                hour: if i == 0 { None } else { hour },
                icon_kind: wmo_info(code, day).1,
                temp_text: format!("{:.0}°", norm_zero(temp)),
                rain_text: if rain >= 20.0 {
                    format!("{rain:.0}%")
                } else {
                    String::new()
                },
            })
        })
        .take(HOURLY_COLUMNS)
        .collect()
}

/// "Now", "15:00" or "3 PM".
pub fn hour_label(hour: Option<u32>, use_24h: bool) -> String {
    match hour {
        None => "Now".into(),
        Some(h) if use_24h => format!("{h:02}:00"),
        Some(h) => format!(
            "{} {}",
            if h % 12 == 0 { 12 } else { h % 12 },
            if h < 12 { "AM" } else { "PM" }
        ),
    }
}

/// Weather slide: scene, day/night, details and the hourly strip.
pub fn apply_slide(w: &MainWindow, snap: &WeatherSnapshot, use_24h: bool) {
    let pack = w.global::<Pack>();
    pack.set_wx_scene(snap.icon_kind);
    pack.set_wx_night(!snap.is_day);
    pack.set_wx_feels(snap.feels_text.clone().into());
    pack.set_wx_humidity(snap.humidity_text.clone().into());
    pack.set_wx_wind(snap.wind_text.clone().into());
    let hours: Vec<HourRow> = snap
        .hours
        .iter()
        .map(|h| HourRow {
            time: hour_label(h.hour, use_24h).into(),
            icon: h.icon_kind,
            temp: h.temp_text.clone().into(),
            rain: h.rain_text.clone().into(),
        })
        .collect();
    pack.set_wx_hours(slint::ModelRc::new(slint::VecModel::from(hours)));
}

/// "Today" for the first entry, else the short weekday of an ISO date ("2026-12-09" -> "Wed").
pub fn forecast_day_name(index: usize, iso_date: Option<&str>) -> String {
    if index == 0 {
        return "Today".into();
    }
    iso_date
        .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        .map(|d| d.format("%a").to_string())
        .unwrap_or_else(|| format!("+{index}d"))
}

fn build_forecast(d: &OpenMeteoDaily) -> Vec<ForecastEntry> {
    let n = d
        .temperature_2m_max
        .len()
        .min(d.temperature_2m_min.len())
        .min(FORECAST_DAYS);
    (0..n)
        .map(|i| ForecastEntry {
            day: forecast_day_name(i, d.time.get(i).map(String::as_str)),
            // Daily codes describe the day as a whole: always use the daytime icon.
            icon_kind: d
                .weather_code
                .get(i)
                .map(|c| wmo_info(*c, true).1)
                .unwrap_or(3),
            hi_text: format!("{:.0}°", norm_zero(d.temperature_2m_max[i])),
            lo_text: format!("{:.0}°", norm_zero(d.temperature_2m_min[i])),
        })
        .collect()
}

/// Show the forecast on the home card (also used by the simulator and the screenshots).
pub fn apply_forecast(w: &MainWindow, forecast: &[ForecastEntry]) {
    let days: Vec<ForecastDay> = forecast
        .iter()
        .take(FORECAST_DAYS)
        .map(|f| ForecastDay {
            day: f.day.clone().into(),
            icon: f.icon_kind,
            hi: f.hi_text.clone().into(),
            lo: f.lo_text.clone().into(),
        })
        .collect();
    w.global::<Pack>()
        .set_forecast(slint::ModelRc::new(slint::VecModel::from(days)));
}

/// The freshness line of the weather slide: "Updated 09:39", or "Offline · from 06:00" once a fetch has
/// failed after an earlier success ("" before the first success).
pub fn weather_note(
    last_ok: Option<chrono::DateTime<chrono::Local>>,
    fetch_ok: bool,
    now: chrono::DateTime<chrono::Local>,
) -> String {
    let Some(at) = last_ok else {
        return String::new();
    };
    let when = super::slides::format_when(at, now);
    if fetch_ok {
        format!("Updated {when}")
    } else {
        format!("Offline · from {when}")
    }
}

fn apply_note(weak: &Weak<MainWindow>, note: String) {
    let weak = weak.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(w) = weak.upgrade() {
            w.global::<Pack>().set_wx_note(note.into());
        }
    });
}

async fn fetch_once(client: &reqwest::Client, cfg: &UiSettings) -> Result<WeatherSnapshot> {
    let url = build_forecast_url(cfg.lat, cfg.lon, cfg.fahrenheit);
    let resp = client.get(&url).send().await?.error_for_status()?;
    let body = resp.text().await?;
    parse_open_meteo(&body, &cfg.city, cfg.fahrenheit)
}

fn apply_snapshot(weak: &Weak<MainWindow>, snap: WeatherSnapshot, use_24h: bool) {
    let weak = weak.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(w) = weak.upgrade() {
            apply_slide(&w, &snap, use_24h);
            w.set_weather_temp(snap.temp_text.into());
            w.set_weather_cond(snap.condition.into());
            w.set_weather_hilo(snap.hilo_text.into());
            w.set_weather_city(snap.city.into());
            w.set_weather_icon(snap.icon_kind);
            apply_forecast(&w, &snap.forecast);
        }
    });
}

pub fn spawn(
    rt: &tokio::runtime::Handle,
    mut settings_rx: watch::Receiver<UiSettings>,
    weak: Weak<MainWindow>,
) {
    rt.spawn(async move {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent("dexa-homepot/0.1")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        let mut retry_backoff_s = 20u64;
        let mut last_ok: Option<chrono::DateTime<chrono::Local>> = None;
        loop {
            let cfg = settings_rx.borrow_and_update().clone();
            let wait = match fetch_once(&client, &cfg).await {
                Ok(snap) => {
                    retry_backoff_s = 20;
                    let now = chrono::Local::now();
                    last_ok = Some(now);
                    apply_snapshot(&weak, snap, cfg.use_24h);
                    apply_note(&weak, weather_note(last_ok, true, now));
                    Duration::from_secs(15 * 60)
                }
                Err(err) => {
                    tracing::warn!("weather fetch failed for {}: {err:#}", cfg.city);
                    apply_note(&weak, weather_note(last_ok, false, chrono::Local::now()));
                    let d = Duration::from_secs(retry_backoff_s);
                    retry_backoff_s = (retry_backoff_s * 3).min(15 * 60);
                    d
                }
            };

            tokio::select! {
                // Slower on battery, not at all in School Carry Mode.
                _ = crate::services::power_save::poll_sleep(wait) => {}
                res = settings_rx.changed() => {
                    if res.is_err() {
                        break;
                    }
                    retry_backoff_s = 20;
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wmo_codes_map_correctly() {
        assert_eq!(wmo_info(0, true), ("Clear", 0));
        assert_eq!(wmo_info(0, false), ("Clear", 1));
        assert_eq!(wmo_info(2, true), ("Partly cloudy", 2));
        assert_eq!(wmo_info(45, true), ("Fog", 4));
        assert_eq!(wmo_info(63, true), ("Rain", 5));
        assert_eq!(wmo_info(73, false), ("Snow", 6));
        assert_eq!(wmo_info(95, true), ("Thunderstorm", 7));
        assert_eq!(wmo_info(999, true), ("Cloudy", 3));
    }

    #[test]
    fn weather_note_says_updated_or_offline() {
        use chrono::TimeZone;
        let now = chrono::Local
            .with_ymd_and_hms(2026, 12, 7, 9, 42, 0)
            .unwrap();
        let at = chrono::Local
            .with_ymd_and_hms(2026, 12, 7, 9, 39, 0)
            .unwrap();
        assert_eq!(
            weather_note(None, false, now),
            "",
            "nothing before the first success"
        );
        assert_eq!(weather_note(Some(at), true, now), "Updated 09:39");
        assert_eq!(weather_note(Some(at), false, now), "Offline · from 09:39");
    }

    #[test]
    fn format_temp_avoids_negative_zero() {
        assert_eq!(format_temp(-0.2, false), "0°C");
        assert_eq!(format_temp(14.6, false), "15°C");
        assert_eq!(format_temp(71.4, true), "71°F");
    }

    #[test]
    fn parse_open_meteo_payload() {
        let json = r#"{
            "current": { "temperature_2m": 13.7, "weather_code": 2, "is_day": 1 },
            "daily": { "temperature_2m_max": [16.2], "temperature_2m_min": [7.8] }
        }"#;
        let snap = parse_open_meteo(json, "Prague", false).unwrap();
        assert_eq!(snap.temp_text, "14°C");
        assert_eq!(snap.condition, "Partly cloudy");
        assert_eq!(snap.hilo_text, "H 16° · L 8°");
        assert_eq!(snap.city, "Prague");
        assert_eq!(snap.icon_kind, 2);
        // Old-style payload without dates or daily codes still gives one usable entry.
        assert_eq!(
            snap.forecast,
            vec![ForecastEntry {
                day: "Today".into(),
                icon_kind: 3,
                hi_text: "16°".into(),
                lo_text: "8°".into()
            }]
        );
    }

    #[test]
    fn parse_five_day_forecast() {
        let json = r#"{
            "current": { "temperature_2m": 3.2, "weather_code": 3, "is_day": 0 },
            "daily": {
                "time": ["2026-12-08", "2026-12-09", "2026-12-10", "2026-12-11", "2026-12-12", "2026-12-13"],
                "weather_code": [3, 61, 71, 0, 95, 2],
                "temperature_2m_max": [4.4, 6.1, -0.3, 2.0, 5.5, 7.0],
                "temperature_2m_min": [-1.6, 1.2, -4.8, -3.0, 0.4, 1.0]
            }
        }"#;
        let snap = parse_open_meteo(json, "Prague", false).unwrap();
        assert_eq!(snap.forecast.len(), FORECAST_DAYS);
        let days: Vec<&str> = snap.forecast.iter().map(|f| f.day.as_str()).collect();
        assert_eq!(days, ["Today", "Wed", "Thu", "Fri", "Sat"]);
        let icons: Vec<i32> = snap.forecast.iter().map(|f| f.icon_kind).collect();
        assert_eq!(icons, [3, 5, 6, 0, 7]);
        assert_eq!(snap.forecast[0].hi_text, "4°");
        assert_eq!(snap.forecast[0].lo_text, "-2°");
        assert_eq!(snap.forecast[2].hi_text, "0°");
        assert_eq!(snap.hilo_text, "H 4° · L -2°");
    }

    #[test]
    fn build_url_contains_coords_and_units() {
        let u = build_forecast_url(50.0755, 14.4378, true);
        assert!(u.contains("latitude=50.0755"));
        assert!(u.contains("longitude=14.4378"));
        assert!(u.contains("temperature_unit=fahrenheit"));
        assert!(u.contains("forecast_days=5"));
        assert!(u.contains("daily=weather_code,"));
        assert!(u.contains("hourly=temperature_2m,weather_code,precipitation_probability,is_day"));
        assert!(u.contains("wind_speed_unit=mph"));
    }

    #[test]
    fn parse_slide_extras_and_hours() {
        let json = r#"{
            "current": { "temperature_2m": 3.2, "weather_code": 61, "is_day": 0,
                         "apparent_temperature": -0.4, "relative_humidity_2m": 87, "wind_speed_10m": 14.6 },
            "hourly": {
                "time": ["2026-12-09T21:00","2026-12-09T22:00","2026-12-09T23:00","2026-12-10T00:00","2026-12-10T01:00",
                         "2026-12-10T02:00","2026-12-10T03:00"],
                "temperature_2m": [3.2, 3.0, 2.7, 2.1, null, 1.5, 0.9],
                "weather_code": [61, 61, 63, 3, 3, 71, 71],
                "precipitation_probability": [80, 75, 60, 10, 5, 35, 40],
                "is_day": [0, 0, 0, 0, 0, 0, 0]
            }
        }"#;
        let snap = parse_open_meteo(json, "Prague", false).unwrap();
        assert!(!snap.is_day);
        assert_eq!(snap.icon_kind, 5);
        assert_eq!(
            (
                snap.feels_text.as_str(),
                snap.humidity_text.as_str(),
                snap.wind_text.as_str()
            ),
            ("0°", "87%", "15 km/h")
        );
        let h: Vec<(Option<u32>, i32, &str, &str)> = snap
            .hours
            .iter()
            .map(|h| {
                (
                    h.hour,
                    h.icon_kind,
                    h.temp_text.as_str(),
                    h.rain_text.as_str(),
                )
            })
            .collect();
        assert_eq!(
            h,
            [
                (None, 5, "3°", "80%"),
                (Some(0), 3, "2°", ""),
                (Some(3), 6, "1°", "40%")
            ]
        );
        assert_eq!(hour_label(Some(0), false), "12 AM");
        assert_eq!(hour_label(Some(15), false), "3 PM");
        assert_eq!(hour_label(Some(9), true), "09:00");
        // Old answers without the extras still parse.
        let old = parse_open_meteo(
            r#"{"current":{"temperature_2m":1,"weather_code":0}}"#,
            "X",
            false,
        )
        .unwrap();
        assert!(old.hours.is_empty() && old.feels_text.is_empty() && old.is_day);
    }
}
