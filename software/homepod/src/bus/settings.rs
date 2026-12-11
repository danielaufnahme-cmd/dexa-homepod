//! Settings and system-status payloads shown on the settings, power and Wi-Fi screens.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiSettings {
    pub use_24h: bool,
    pub fahrenheit: bool,
    pub city: String,
    pub lat: f64,
    pub lon: f64,
    pub brightness: f32,    // 0.05..=1.0
    pub wallpaper_dim: f32, // 0.0..=0.9
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            use_24h: true,
            fahrenheit: false,
            city: "Prague".into(),
            lat: 50.0755,
            lon: 14.4378,
            brightness: 0.85,
            wallpaper_dim: 0.45,
        }
    }
}

/// Wi-Fi setup hotspot shown on screen (#1). `active == false` hides the card.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WifiSetupInfo {
    pub active: bool,
    pub ssid: String,
    pub password: String,
    /// Captive-portal address, e.g. `http://192.168.4.1:8080`.
    pub url: String,
    /// PNG file with the Wi-Fi QR code ("" = none).
    pub qr_path: String,
}

/// Battery / power telemetry from the INA219 (#5). `available == false` = no sensor (desktop).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PowerInfo {
    pub available: bool,
    pub percent: f32,
    pub voltage: f32,
    pub current_a: f32,
    pub watts: f32,
    pub charging: bool,
    /// Smoothed minutes of runtime left (None while charging / unknown).
    pub runtime_min: Option<u32>,
    pub cycles: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SystemStats {
    pub cpu_temp_c: f32,
    pub load_1m: f32,
    pub rss_mb: f32,
    pub wifi_pct: u8,
    pub disk_free_mb: u64,
    pub uptime_s: u64,
    pub ip: String,
}

/// Small on-device preferences shared by the Web Panel and the SettingsView.
/// Changed with `Command::SetUiPref { key, value }` (key = field name, value = text form).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPrefs {
    /// "modern" | "analog" (a saved face that no longer exists reads as "modern")
    pub clock_face: String,
    pub slideshow: bool,
    pub slideshow_interval_s: u32,
    pub auto_location: bool,
    /// Do Not Disturb: no banners, nudges, greetings or announcements; alarms and timers still ring.
    pub dnd: bool,
    /// Sleep timer of the sleep sounds in minutes (0 = until stopped).
    pub sleep_minutes: u32,
    /// The sleep sound the bedtime routine starts (the last one picked).
    pub sleep_sound: String,
    /// The bedtime routine is on (it ends when an alarm is dismissed or it is switched off).
    pub bedtime: bool,
    /// The profile the one Carry switch turns on: "school" (School Carry, the default) or "carry" (general Carry).
    pub carry_profile: String,
    /// What the ACTION button does (`crate::buttons::ACTION_CHOICES`; empty or unknown = "knob_mode").
    pub action_button: String,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            clock_face: "modern".into(),
            slideshow: false,
            slideshow_interval_s: 12,
            auto_location: false,
            dnd: false,
            sleep_minutes: 0,
            sleep_sound: "rain".into(),
            bedtime: false,
            carry_profile: "school".into(),
            action_button: "knob_mode".into(),
        }
    }
}
