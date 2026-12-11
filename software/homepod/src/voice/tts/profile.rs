//! Night-voice profile: EQ preset, gain, speed and dark-room mode, kept in process-wide atomics.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use crate::config::Config;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EqPreset {
    #[default]
    Normal,
    Bass,
    Voice,
    LateNight,
}

static CURRENT_EQ_PRESET: AtomicU8 = AtomicU8::new(0);
/// Voice loudness in percent (100 = as is); the radar scales it with the listener's distance.
pub(super) static VOICE_GAIN_PCT: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(100);

/// Softer night voice: this multiplies the spoken answers' gain (percent) and the speaking speed goes down a little.
/// It touches only the voice: the speaker volume and the music are never capped by it.
pub(super) static SOFT_GAIN_PCT: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(100);

static SOFT_SPEED_PCT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);
static DARK_ROOM: AtomicBool = AtomicBool::new(false);

/// `[voice_night]`: the softer voice between `start_hour` and `end_hour` (local clock), or whenever the room is dark.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(default)]
pub struct NightVoiceConfig {
    pub enabled: bool,
    pub start_hour: u8,
    pub end_hour: u8,
    /// Gain multiplier of the voice at night (0.3..=1.0).
    pub gain: f32,
    /// Speaking speed at night (0.7..=1.0; 1.0 = normal).
    pub speed: f32,
    /// Also go soft when the radar's camera says the room is dark.
    pub when_dark: bool,
}

impl Default for NightVoiceConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            start_hour: 22,
            end_hour: 7,
            gain: 0.7,
            speed: 0.9,
            when_dark: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceProfile {
    pub gain: f32,
    pub speed: f32,
}

impl VoiceProfile {
    pub const NORMAL: Self = Self {
        gain: 1.0,
        speed: 1.0,
    };
}

/// Which voice to use now. Pure: hour 0..=23, `dark` = the radar says the room is dark.
pub fn select_profile(cfg: &NightVoiceConfig, hour: u8, dark: bool) -> VoiceProfile {
    let h = hour % 24;
    let (s, e) = (cfg.start_hour % 24, cfg.end_hour % 24);
    let in_hours = if s == e {
        false
    } else if s < e {
        h >= s && h < e
    } else {
        h >= s || h < e
    };
    if cfg.enabled && (in_hours || (cfg.when_dark && dark)) {
        VoiceProfile {
            gain: cfg.gain.clamp(0.3, 1.0),
            speed: cfg.speed.clamp(0.7, 1.0),
        }
    } else {
        VoiceProfile::NORMAL
    }
}

/// Use `p` for the next spoken answers.
pub fn set_voice_profile(p: VoiceProfile) {
    SOFT_GAIN_PCT.store(
        (p.gain.clamp(0.3, 1.0) * 100.0).round() as u32,
        Ordering::Relaxed,
    );
    SOFT_SPEED_PCT.store(
        (p.speed.clamp(0.7, 1.0) * 100.0).round() as u32,
        Ordering::Relaxed,
    );
}

pub fn current_voice_profile() -> VoiceProfile {
    VoiceProfile {
        gain: SOFT_GAIN_PCT.load(Ordering::Relaxed) as f32 / 100.0,
        speed: SOFT_SPEED_PCT.load(Ordering::Relaxed) as f32 / 100.0,
    }
}

/// The radar's camera brightness verdict (dark room), set by the radar service.
pub fn set_dark_room(dark: bool) {
    DARK_ROOM.store(dark, Ordering::Relaxed);
}

pub fn dark_room() -> bool {
    DARK_ROOM.load(Ordering::Relaxed)
}

/// For the web panel.
pub fn night_status_json(config: &Config, night_mode: bool) -> serde_json::Value {
    use chrono::Timelike;
    let cfg: NightVoiceConfig = config.section("voice_night");
    let now = select_profile(&cfg, chrono::Local::now().hour() as u8, dark_room());
    serde_json::json!({
        "enabled": cfg.enabled, "start_hour": cfg.start_hour, "end_hour": cfg.end_hour, "gain": cfg.gain, "speed": cfg.speed, "when_dark": cfg.when_dark,
        "dark_room": dark_room(), "night_mode_on": night_mode, "soft_now": now != VoiceProfile::NORMAL,
        "current": { "gain": current_voice_profile().gain, "speed": current_voice_profile().speed },
        "note": "Only the voice gets softer; the speaker volume and the music are not limited.",
    })
}

/// Scale spoken answers (0.5..=2.0).
pub fn set_voice_gain(gain: f32) {
    VOICE_GAIN_PCT.store(
        (gain.clamp(0.5, 2.0) * 100.0).round() as u32,
        Ordering::Relaxed,
    );
}

impl EqPreset {
    const fn to_u8(self) -> u8 {
        match self {
            Self::Normal => 0,
            Self::Bass => 1,
            Self::Voice => 2,
            Self::LateNight => 3,
        }
    }

    const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Bass,
            2 => Self::Voice,
            3 => Self::LateNight,
            _ => Self::Normal,
        }
    }
}

/// Set the active global TTS EQ / loudness preset.
pub fn set_eq_preset(preset: EqPreset) {
    CURRENT_EQ_PRESET.store(preset.to_u8(), Ordering::Relaxed);
}

/// Return the active global TTS EQ / loudness preset.
pub fn current_eq_preset() -> EqPreset {
    EqPreset::from_u8(CURRENT_EQ_PRESET.load(Ordering::Relaxed))
}
