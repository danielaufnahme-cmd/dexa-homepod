//! Auto timezone & weather by location (#3).
//!
//! When the internet comes up (a new hotel network) and `auto_location` is switched on, the rough
//! location is looked up from the public IP address (`ip-api.com`, then `ipinfo.io`). The weather
//! coordinates follow it, and on the device the system timezone too. A city the user typed by hand
//! is never overwritten: it stays until auto location is switched off and on again.
//!
//! Nothing is sent anywhere while `auto_location` is off (the default).

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::Value;

use crate::bus::{Bus, Event};
use crate::services::ServiceState;

#[derive(Debug, Clone, PartialEq)]
pub struct GeoFix {
    pub city: String,
    pub lat: f64,
    pub lon: f64,
    pub timezone: String,
}

pub fn parse_ip_api(v: &Value) -> Option<GeoFix> {
    if v.get("status").and_then(Value::as_str) != Some("success") {
        return None;
    }
    Some(GeoFix {
        city: v.get("city")?.as_str()?.to_owned(),
        lat: v.get("lat")?.as_f64()?,
        lon: v.get("lon")?.as_f64()?,
        timezone: v
            .get("timezone")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
    })
}

pub fn parse_ipinfo(v: &Value) -> Option<GeoFix> {
    let (lat, lon) = v.get("loc")?.as_str()?.split_once(',')?;
    Some(GeoFix {
        city: v.get("city")?.as_str()?.to_owned(),
        lat: lat.trim().parse().ok()?,
        lon: lon.trim().parse().ok()?,
        timezone: v
            .get("timezone")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
    })
}

/// "Europe/Prague"-style names only: this string is handed to `timedatectl`.
pub fn is_valid_timezone(tz: &str) -> bool {
    !tz.is_empty()
        && tz.len() <= 64
        && !tz.starts_with(['/', '-', '.'])
        && !tz.contains("..")
        && tz
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '+' | '-'))
}

pub async fn lookup(http: &reqwest::Client) -> Result<GeoFix> {
    let first: Result<Value> = async {
        Ok(http
            .get("http://ip-api.com/json/?fields=status,city,lat,lon,timezone")
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }
    .await;
    if let Some(fix) = first.ok().as_ref().and_then(parse_ip_api) {
        return Ok(fix);
    }
    let v: Value = http
        .get("https://ipinfo.io/json")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    parse_ipinfo(&v).context("location service gave no usable answer")
}

fn current_timezone() -> String {
    if let Ok(tz) = std::fs::read_to_string("/etc/timezone") {
        return tz.trim().to_owned();
    }
    std::fs::read_link("/etc/localtime")
        .ok()
        .and_then(|p| {
            p.to_string_lossy()
                .split_once("zoneinfo/")
                .map(|(_, tz)| tz.to_owned())
        })
        .unwrap_or_default()
}

/// Only the device changes its system clock zone; a development PC is left alone.
fn may_set_timezone() -> bool {
    cfg!(feature = "pi") || std::env::var("HOMEPOD_SET_TIMEZONE").is_ok_and(|v| v == "1")
}

async fn set_timezone(tz: &str) -> Result<()> {
    anyhow::ensure!(is_valid_timezone(tz), "refusing odd timezone name '{tz}'");
    let status = tokio::process::Command::new("timedatectl")
        .arg("set-timezone")
        .arg(tz)
        .status()
        .await?;
    anyhow::ensure!(status.success(), "timedatectl set-timezone {tz} failed");
    Ok(())
}

/// Apply a location fix. Returns a short description of what changed ("" = nothing).
pub async fn apply(st: &ServiceState, fix: &GeoFix) -> String {
    let mut changed = Vec::new();
    if may_set_timezone() && is_valid_timezone(&fix.timezone) && current_timezone() != fix.timezone
    {
        match set_timezone(&fix.timezone).await {
            Ok(()) => changed.push(fix.timezone.clone()),
            Err(e) => tracing::warn!("auto location: {e:#}"),
        }
    }
    match st.settings.set_auto_location(&fix.city, fix.lat, fix.lon) {
        Ok(true) => changed.push(format!("weather for {}", fix.city)),
        Ok(false) => {}
        Err(e) => tracing::warn!("auto location: saving failed: {e:#}"),
    }
    changed.join(", ")
}

pub fn spawn(bus: Bus, st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let mut rx = bus.subscribe();
    rt.spawn(async move {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(8))
            .build()
            .unwrap_or_default();
        let mut was_enabled = st.prefs.snapshot().auto_location;
        let mut online = false;
        loop {
            let trigger = match rx.recv().await {
                Ok(Event::Offline(off)) => {
                    online = !off;
                    online
                }
                // Switching it on looks the place up right away and drops a hand-typed city.
                Ok(Event::UiPrefs(p)) => {
                    let turned_on = p.auto_location && !was_enabled;
                    was_enabled = p.auto_location;
                    if turned_on {
                        let _ = st.settings.clear_manual_city();
                    }
                    turned_on && online
                }
                Ok(_) => false,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => false,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            };
            if !trigger || !st.prefs.snapshot().auto_location {
                continue;
            }
            match lookup(&http).await {
                Ok(fix) => {
                    let what = apply(&st, &fix).await;
                    if !what.is_empty() {
                        bus.emit(Event::Toast(format!("Location: {what}")));
                    }
                }
                Err(e) => tracing::info!("auto location: lookup failed: {e:#}"),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn both_location_services_are_parsed() {
        let a = parse_ip_api(&json!({"status":"success","city":"Vienna","lat":48.2,"lon":16.37,"timezone":"Europe/Vienna"})).unwrap();
        assert_eq!(
            a,
            GeoFix {
                city: "Vienna".into(),
                lat: 48.2,
                lon: 16.37,
                timezone: "Europe/Vienna".into()
            }
        );
        assert!(parse_ip_api(&json!({"status":"fail","message":"private range"})).is_none());

        let b = parse_ipinfo(
            &json!({"city":"Brno","loc":"49.1952,16.6080","timezone":"Europe/Prague"}),
        )
        .unwrap();
        assert_eq!(b.city, "Brno");
        assert!((b.lon - 16.608).abs() < 1e-9);
        assert!(parse_ipinfo(&json!({"city":"Brno","loc":"nowhere"})).is_none());
    }

    #[test]
    fn only_plain_timezone_names_reach_timedatectl() {
        for ok in [
            "Europe/Prague",
            "America/Argentina/Buenos_Aires",
            "Etc/GMT+2",
            "UTC",
        ] {
            assert!(is_valid_timezone(ok), "{ok}");
        }
        for bad in [
            "",
            "../etc/passwd",
            "/etc/shadow",
            "Europe/Prague; reboot",
            "-h",
            "a b",
        ] {
            assert!(!is_valid_timezone(bad), "{bad}");
        }
    }

    #[tokio::test]
    async fn a_hand_typed_city_is_kept() {
        let dir = std::env::temp_dir().join(format!("homepod-geo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let st = ServiceState::new_for_test(
            bus,
            Arc::new(crate::config::Config::default()),
            dir.clone(),
        );
        let fix = GeoFix {
            city: "Vienna".into(),
            lat: 48.2,
            lon: 16.37,
            timezone: String::new(),
        };

        assert!(apply(&st, &fix).await.contains("Vienna"));
        assert_eq!(st.settings.snapshot().ui.city, "Vienna");
        assert_eq!(
            apply(&st, &fix).await,
            "",
            "same place again changes nothing"
        );

        st.settings.mark_manual_city("Oslo", 59.91, 10.75).unwrap();
        assert_eq!(apply(&st, &fix).await, "");
        assert_eq!(st.settings.snapshot().ui.city, "Oslo");

        st.settings.clear_manual_city().unwrap();
        assert!(apply(&st, &fix).await.contains("Vienna"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
