//! Runtime device settings persistence, Open-Meteo city geocoding, auto night mode,
//! audio EQ preset persistence, and Event emission.

use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::bus::{Bus, Command, DisplayMode, Event, UiSettings};
use crate::config::Config;
use crate::voice::tts::EqPreset;

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
struct WeatherConfig {
    city: Option<String>,
    lat: Option<f64>,
    lon: Option<f64>,
    fahrenheit: Option<bool>,
    use_24h: Option<bool>,
    brightness: Option<f32>,
    wallpaper_dim: Option<f32>,
    auto_night_mode: Option<bool>,
    night_start_hour: Option<u8>,
    night_end_hour: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedSettings {
    pub ui: UiSettings,
    pub night_mode: bool,
    pub auto_night_mode: bool,
    pub night_start_hour: u8,
    pub night_end_hour: u8,
    pub display_mode: DisplayMode,
    pub sound_guard: bool,
    pub eq_preset: String,
    /// The weather city was typed by hand: auto location (#3) leaves it alone.
    pub manual_city: bool,
}

impl Default for PersistedSettings {
    fn default() -> Self {
        Self {
            ui: UiSettings::default(),
            night_mode: false,
            auto_night_mode: false,
            night_start_hour: 22,
            night_end_hour: 7,
            display_mode: DisplayMode::TouchWake,
            sound_guard: false,
            eq_preset: "normal".into(),
            manual_city: false,
        }
    }
}

pub fn parse_eq_preset(raw: &str) -> Result<(EqPreset, &'static str)> {
    match raw
        .trim()
        .to_ascii_lowercase()
        .replace(['-', ' '], "_")
        .as_str()
    {
        "normal" | "flat" | "off" | "default" => Ok((EqPreset::Normal, "normal")),
        "bass" | "bass_boost" => Ok((EqPreset::Bass, "bass")),
        "voice" | "vocal" | "speech" | "podcast" => Ok((EqPreset::Voice, "voice")),
        "late_night" | "latenight" | "night" => Ok((EqPreset::LateNight, "late_night")),
        other => {
            anyhow::bail!("Unknown EQ preset '{other}'. Use normal, bass, voice, or late_night.")
        }
    }
}

pub fn is_night_hour(hour: u8, start_hour: u8, end_hour: u8) -> bool {
    let h = hour % 24;
    let s = start_hour % 24;
    let e = end_hour % 24;
    if s == e {
        return false;
    }
    if s < e {
        h >= s && h < e
    } else {
        h >= s || h < e
    }
}

pub struct SettingsService {
    bus: Bus,
    http: reqwest::Client,
    state_path: Option<PathBuf>,
    inner: Mutex<PersistedSettings>,
}

impl SettingsService {
    pub fn new_in(bus: Bus, config: &Config, data_dir: PathBuf) -> Self {
        Self::new_with_path(
            bus,
            config,
            Some(data_dir.join("state").join("settings.toml")),
        )
    }

    fn new_with_path(bus: Bus, config: &Config, state_path: Option<PathBuf>) -> Self {
        let mut settings: PersistedSettings = match &state_path {
            Some(p) => std::fs::read_to_string(p)
                .ok()
                .and_then(|s| toml::from_str(&s).ok())
                .unwrap_or_default(),
            None => crate::config::load_state("settings"),
        };

        // Apply `[weather]` defaults when no saved state file exists yet.
        let exists = state_path
            .as_ref()
            .cloned()
            .unwrap_or_else(|| {
                crate::config::data_dir()
                    .join("state")
                    .join("settings.toml")
            })
            .exists();
        if !exists {
            let w: WeatherConfig = config.section("weather");
            if let Some(c) = w.city.filter(|s| !s.trim().is_empty()) {
                settings.ui.city = c;
            }
            if let Some(lat) = w.lat {
                settings.ui.lat = lat;
            }
            if let Some(lon) = w.lon {
                settings.ui.lon = lon;
            }
            if let Some(f) = w.fahrenheit {
                settings.ui.fahrenheit = f;
            }
            if let Some(h24) = w.use_24h {
                settings.ui.use_24h = h24;
            }
            if let Some(b) = w.brightness {
                settings.ui.brightness = b.clamp(0.05, 1.0);
            }
            if let Some(d) = w.wallpaper_dim {
                settings.ui.wallpaper_dim = d.clamp(0.0, 0.9);
            }
            if let Some(anm) = w.auto_night_mode {
                settings.auto_night_mode = anm;
            }
            if let Some(sh) = w.night_start_hour {
                settings.night_start_hour = sh % 24;
            }
            if let Some(eh) = w.night_end_hour {
                settings.night_end_hour = eh % 24;
            }
        }

        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap_or_default();

        Self {
            bus,
            http,
            state_path,
            inner: Mutex::new(settings),
        }
    }

    fn persist(&self, s: &PersistedSettings) -> Result<()> {
        if let Some(p) = &self.state_path {
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let tmp = p.with_extension("toml.tmp");
            std::fs::write(&tmp, toml::to_string(s)?)?;
            std::fs::rename(tmp, p)?;
            Ok(())
        } else {
            crate::config::save_state("settings", s)
        }
    }

    pub fn snapshot(&self) -> PersistedSettings {
        self.inner.lock().unwrap().clone()
    }

    pub fn emit_all(&self) {
        let s = self.snapshot();
        self.bus.emit(Event::UiSettings(s.ui));
        self.bus.emit(Event::NightMode(s.night_mode));
        self.bus.emit(Event::DisplayMode(s.display_mode));
        self.bus.send(Command::SetSoundGuard(s.sound_guard));
        if let Ok((preset, _)) = parse_eq_preset(&s.eq_preset) {
            crate::voice::tts::set_eq_preset(preset);
        }
    }

    pub fn set_night_mode(&self, enabled: bool) -> Result<()> {
        let mut s = self.inner.lock().unwrap();
        s.night_mode = enabled;
        self.persist(&s)?;
        drop(s);
        self.bus.emit(Event::NightMode(enabled));
        self.bus.emit(Event::Toast(if enabled {
            "Night mode on".into()
        } else {
            "Night mode off".into()
        }));
        Ok(())
    }

    pub fn set_auto_night_mode(
        &self,
        enabled: Option<bool>,
        start_hour: Option<u8>,
        end_hour: Option<u8>,
    ) -> Result<PersistedSettings> {
        let mut s = self.inner.lock().unwrap();
        if let Some(en) = enabled {
            s.auto_night_mode = en;
        }
        if let Some(sh) = start_hour {
            s.night_start_hour = sh % 24;
        }
        if let Some(eh) = end_hour {
            s.night_end_hour = eh % 24;
        }
        self.persist(&s)?;
        let snap = s.clone();
        drop(s);
        self.bus.emit(Event::Toast(if snap.auto_night_mode {
            format!(
                "Auto night mode: {:02}:00-{:02}:00",
                snap.night_start_hour, snap.night_end_hour
            )
        } else {
            "Auto night mode off".into()
        }));
        Ok(snap)
    }

    pub fn set_eq_preset(&self, raw: &str) -> Result<&'static str> {
        let (preset, canonical) = parse_eq_preset(raw)?;
        let mut s = self.inner.lock().unwrap();
        s.eq_preset = canonical.to_string();
        self.persist(&s)?;
        drop(s);
        crate::voice::tts::set_eq_preset(preset);
        self.bus
            .emit(Event::Toast(format!("Audio EQ: {canonical}")));
        Ok(canonical)
    }

    /// Replace a saved `Off` with `TouchWake`, quietly (no event, no toast).
    pub fn reset_display_mode_off(&self) -> Result<()> {
        let mut s = self.inner.lock().unwrap();
        if s.display_mode == DisplayMode::Off {
            s.display_mode = DisplayMode::TouchWake;
            self.persist(&s)?;
        }
        Ok(())
    }

    pub fn set_display_mode(&self, mode: DisplayMode) -> Result<()> {
        let mut s = self.inner.lock().unwrap();
        s.display_mode = mode;
        self.persist(&s)?;
        drop(s);
        self.bus.emit(Event::DisplayMode(mode));
        let label = match mode {
            DisplayMode::Off => "Screen: off",
            DisplayMode::TouchWake => "Screen: wake on touch",
            DisplayMode::AlwaysOn => "Screen: always on",
        };
        self.bus.emit(Event::Toast(label.into()));
        Ok(())
    }

    pub fn set_sound_guard(&self, enabled: bool) -> Result<()> {
        let mut s = self.inner.lock().unwrap();
        s.sound_guard = enabled;
        self.persist(&s)?;
        drop(s);
        self.bus.send(Command::SetSoundGuard(enabled));
        self.bus.emit(Event::Toast(if enabled {
            "Sound guard enabled".into()
        } else {
            "Sound guard disabled".into()
        }));
        Ok(())
    }

    pub async fn update_ui(
        &self,
        use_24h: Option<bool>,
        fahrenheit: Option<bool>,
        city: Option<&str>,
        brightness: Option<f32>,
        wallpaper_dim: Option<f32>,
    ) -> Result<UiSettings> {
        let geocoded = match city.map(str::trim).filter(|c| !c.is_empty()) {
            Some(c) => Some(self.geocode_city(c).await?),
            None => None,
        };

        let ui = {
            let mut s = self.inner.lock().unwrap();
            if let Some(v) = use_24h {
                s.ui.use_24h = v;
            }
            if let Some(v) = fahrenheit {
                s.ui.fahrenheit = v;
            }
            if let Some((name, lat, lon)) = geocoded {
                s.manual_city = true;
                s.ui.city = name;
                s.ui.lat = lat;
                s.ui.lon = lon;
            }
            if let Some(b) = brightness {
                s.ui.brightness = b.clamp(0.05, 1.0);
            }
            if let Some(d) = wallpaper_dim {
                s.ui.wallpaper_dim = d.clamp(0.0, 0.9);
            }
            self.persist(&s)?;
            s.ui.clone()
        };

        self.bus.emit(Event::UiSettings(ui.clone()));
        self.bus.emit(Event::Toast("Settings updated".into()));
        Ok(ui)
    }

    /// Location found from the network (#3). Ignored while a hand-typed city is set.
    /// Returns true if the weather location changed.
    pub fn set_auto_location(&self, city: &str, lat: f64, lon: f64) -> Result<bool> {
        let ui = {
            let mut s = self.inner.lock().unwrap();
            let same =
                s.ui.city == city && (s.ui.lat - lat).abs() < 0.05 && (s.ui.lon - lon).abs() < 0.05;
            if s.manual_city || same || city.trim().is_empty() {
                return Ok(false);
            }
            s.ui.city = city.to_owned();
            s.ui.lat = lat;
            s.ui.lon = lon;
            self.persist(&s)?;
            s.ui.clone()
        };
        self.bus.emit(Event::UiSettings(ui));
        Ok(true)
    }

    /// Set the city by hand without a geocoding request (already known coordinates). Used by the geo tests.
    #[cfg(test)]
    pub fn mark_manual_city(&self, city: &str, lat: f64, lon: f64) -> Result<()> {
        let ui = {
            let mut s = self.inner.lock().unwrap();
            s.manual_city = true;
            s.ui.city = city.to_owned();
            s.ui.lat = lat;
            s.ui.lon = lon;
            self.persist(&s)?;
            s.ui.clone()
        };
        self.bus.emit(Event::UiSettings(ui));
        Ok(())
    }

    pub fn clear_manual_city(&self) -> Result<()> {
        let mut s = self.inner.lock().unwrap();
        if s.manual_city {
            s.manual_city = false;
            self.persist(&s)?;
        }
        Ok(())
    }

    async fn geocode_city(&self, city: &str) -> Result<(String, f64, f64)> {
        let mut url = reqwest::Url::parse("https://geocoding-api.open-meteo.com/v1/search")?;
        url.query_pairs_mut()
            .append_pair("name", city)
            .append_pair("count", "1");

        let resp: serde_json::Value = self
            .http
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let first = resp
            .get("results")
            .and_then(|r| r.as_array())
            .and_then(|a| a.first())
            .ok_or_else(|| anyhow::anyhow!("City '{city}' not found"))?;
        let name = first
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or(city)
            .to_string();
        let lat = first
            .get("latitude")
            .and_then(|v| v.as_f64())
            .ok_or_else(|| anyhow::anyhow!("Missing latitude"))?;
        let lon = first
            .get("longitude")
            .and_then(|v| v.as_f64())
            .ok_or_else(|| anyhow::anyhow!("Missing longitude"))?;
        Ok((name, lat, lon))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_night_mode_defaults_false_and_hour_check() {
        let def = PersistedSettings::default();
        assert!(!def.auto_night_mode);
        assert_eq!(def.night_start_hour, 22);
        assert_eq!(def.night_end_hour, 7);

        assert!(is_night_hour(22, 22, 7));
        assert!(is_night_hour(23, 22, 7));
        assert!(is_night_hour(0, 22, 7));
        assert!(is_night_hour(6, 22, 7));
        assert!(!is_night_hour(7, 22, 7));
        assert!(!is_night_hour(14, 22, 7));
        assert!(!is_night_hour(21, 22, 7));
    }

    #[tokio::test]
    async fn settings_persist_and_emit() {
        let dir = std::env::temp_dir().join(format!("homepot-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let cfg = Config::default();
        let svc = SettingsService::new_in(bus.clone(), &cfg, dir.clone());
        assert!(!svc.snapshot().auto_night_mode);

        let ui = svc
            .update_ui(Some(false), Some(true), None, Some(0.5), Some(0.2))
            .await
            .unwrap();
        assert!(!ui.use_24h);
        assert!(ui.fahrenheit);
        assert!((ui.brightness - 0.5).abs() < 1e-6);

        let ev = rx.recv().await.unwrap();
        assert!(matches!(ev, Event::UiSettings(_)));

        svc.set_auto_night_mode(Some(true), Some(23), Some(6))
            .unwrap();

        let svc2 = SettingsService::new_in(bus, &cfg, dir.clone());
        let snap = svc2.snapshot();
        assert!(!snap.ui.use_24h);
        assert!(snap.ui.fahrenheit);
        assert!(snap.auto_night_mode);
        assert_eq!(snap.night_start_hour, 23);
        assert_eq!(snap.night_end_hour, 6);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
