//! Config sections `[fan_guard]`, `[usb_guard]` and `[travel_mode]`.

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct FanGuardConfig {
    pub enabled: bool,
    /// The fan always runs on its own at and above this temperature.
    pub max_temp_c: f32,
}

impl Default for FanGuardConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_temp_c: 75.0,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct UsbGuardConfig {
    pub enabled: bool,
    /// "cut" switches the USB-A ports off; "warn" only raises an alert.
    pub mode: String,
    /// Cut or warn at this charge or lower, on battery only.
    pub percent: f32,
    /// `uhubctl -l`: hub location (empty = uhubctl default).
    pub location: String,
    /// `uhubctl -p`: ports (empty = all ports of the hub).
    pub ports: String,
}

impl Default for UsbGuardConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: "cut".into(),
            percent: 20.0,
            location: String::new(),
            ports: String::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct TravelModeConfig {
    pub governor: String,
    /// CPU frequency cap in kHz.
    pub max_khz: u64,
    /// Screen brightness while on (0.05..=1.0).
    pub brightness: f32,
}

impl Default for TravelModeConfig {
    fn default() -> Self {
        Self {
            governor: "powersave".into(),
            max_khz: 1_000_000,
            brightness: 0.15,
        }
    }
}
