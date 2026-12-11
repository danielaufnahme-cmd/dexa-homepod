//! The carry switches, what the loop measures, and the effects a mode change asks for.

use super::*;

/// The switches of the modes (kept across restarts in `state/carry.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CarryFlags {
    pub mode: CarryKind,
    pub since_unix: i64,
    pub away: AwayTracker,
    pub keep_wifi: bool,
    pub offline_cores: bool,
    pub pretrip_charge: bool,
    /// Power-bank switch.
    pub usb_on: bool,
    /// Latched by the 20 % rule until wall power is back.
    pub usb_cut: bool,
    pub sun_boost: bool,
    pub offline_first: bool,
    /// Offline-first was switched on by the connection dropping (it goes off again by itself).
    pub offline_auto: bool,
    pub screen_off_audio: bool,
    pub hotel_router: bool,
    pub privacy_lock: bool,
    pub monitor_choice: String,
}

impl Default for CarryFlags {
    fn default() -> Self {
        Self {
            mode: CarryKind::Off,
            since_unix: 0,
            away: AwayTracker::default(),
            keep_wifi: false,
            offline_cores: false,
            pretrip_charge: false,
            usb_on: true,
            usb_cut: false,
            sun_boost: false,
            offline_first: false,
            offline_auto: false,
            screen_off_audio: false,
            hotel_router: false,
            privacy_lock: false,
            monitor_choice: String::new(),
        }
    }
}

/// What the loop measures (not saved).
#[derive(Debug, Clone, Default)]
pub(super) struct Live {
    pub(super) power: PowerInfo,
    pub(super) temp_c: Option<f32>,
    pub(super) usb_watts: f32,
    pub(super) usb_est: UsbEstimator,
    pub(super) tethered: bool,
    pub(super) captive_url: String,
    pub(super) hdmi: bool,
    pub(super) music_playing: bool,
    pub(super) cinema_playing: bool,
    pub(super) thermal_warned: bool,
}

pub(super) static OFFLINE_FIRST: AtomicBool = AtomicBool::new(false);

/// Carry Mode "zero-lag offline first": skip the cloud, use what is on the NVMe.
pub fn offline_first() -> bool {
    OFFLINE_FIRST.load(Ordering::Relaxed)
}

/// What changing the mode or a switch asks the caller to do (the service loop runs these; tests read them).
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Emit(Event),
    Send(Command),
    /// Sync and power off.
    Shutdown(&'static str),
    HotelRouter(bool),
    ProbeCaptive,
    PrivacyLock,
    ChargeLimit(u32),
}
