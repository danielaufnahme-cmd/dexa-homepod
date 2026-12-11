//! Tests of `weather`.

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
    // The finer line icons: drizzle, heavy rain, sleet and partly cloudy at night.
    assert_eq!(wmo_info(53, true), ("Drizzle", 8));
    assert_eq!(wmo_info(65, true), ("Heavy rain", 9));
    assert_eq!(wmo_info(82, false), ("Heavy showers", 9));
    assert_eq!(wmo_info(66, true), ("Freezing rain", 10));
    assert_eq!(wmo_info(56, true), ("Freezing drizzle", 10));
    assert_eq!(wmo_info(2, false), ("Partly cloudy", 11));
    assert_eq!(wmo_info(1, false), ("Mostly clear", 11));
}

#[test]
fn every_icon_has_a_sky_scene() {
    // Scenes 0..=7 are the sky pictures; every icon code maps onto one of them.
    for icon in 0..=7 {
        assert_eq!(scene_for_icon(icon), icon);
    }
    assert_eq!(scene_for_icon(8), 5, "drizzle: rain sky");
    assert_eq!(scene_for_icon(9), 5, "heavy rain: rain sky");
    assert_eq!(scene_for_icon(10), 5, "sleet: rain sky");
    assert_eq!(
        scene_for_icon(11),
        2,
        "partly cloudy night: partly cloudy sky"
    );
    assert_eq!(scene_for_icon(12), 3);
    for code in [0, 1, 2, 3, 45, 51, 56, 61, 65, 66, 71, 80, 82, 85, 95, 999] {
        for day in [true, false] {
            assert!((0..=7).contains(&scene_for_icon(wmo_info(code, day).1)));
        }
    }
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
