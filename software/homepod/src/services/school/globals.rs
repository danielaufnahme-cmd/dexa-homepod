//! Globals other parts ask without holding the service (`audio_allowed`, `camera_allowed`, `touch_locked`, ...).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use super::config::SchoolConfig;
use super::rules::{
    audio_allowed_for, buttons_need_hold_for, camera_allowed_for, guard_active_for,
    touch_locked_for, wake_word_allowed_for, CarryKind, LockInputs, ScreenGuard,
};

pub(super) static SCHOOL_ON: AtomicBool = AtomicBool::new(false);
pub(super) static ALLOW_SOUND: AtomicBool = AtomicBool::new(false);
static CARRY: AtomicU8 = AtomicU8::new(0);
static SCREEN_OFF: AtomicBool = AtomicBool::new(false);
static SCREEN_OFF_AUDIO: AtomicBool = AtomicBool::new(false);
static STANDBY: AtomicBool = AtomicBool::new(false);
/// Carry guard: wake brightness in percent (0 = the user's brightness) and the idle seconds.
static CARRY_BRIGHT_PCT: AtomicU8 = AtomicU8::new(0);
static CARRY_IDLE_S: AtomicU32 = AtomicU32::new(18);
/// The next guard change must turn the screen off at once.
static SLEEP_REQUEST: AtomicBool = AtomicBool::new(false);
pub(super) static CONFIG: OnceLock<SchoolConfig> = OnceLock::new();

/// The lock inputs as they are right now.
pub fn inputs() -> LockInputs {
    LockInputs {
        school_mode: SCHOOL_ON.load(Ordering::Relaxed),
        allow_sound: ALLOW_SOUND.load(Ordering::Relaxed),
        recording: crate::services::lectures::recording(),
        carry: CarryKind::from_u8(CARRY.load(Ordering::Relaxed)),
        screen_off: SCREEN_OFF.load(Ordering::Relaxed),
        screen_off_audio: SCREEN_OFF_AUDIO.load(Ordering::Relaxed),
        standby: STANDBY.load(Ordering::Relaxed),
    }
}

/// May sound leave the speaker right now? Every playback path asks this.
pub fn audio_allowed() -> bool {
    audio_allowed_for(&inputs())
}

pub fn wake_word_allowed() -> bool {
    wake_word_allowed_for(&inputs())
}

pub fn camera_allowed() -> bool {
    camera_allowed_for(&inputs())
}

/// Touches are ignored right now (the UI asks before it does anything with a tap).
pub fn touch_locked() -> bool {
    touch_locked_for(&inputs())
}

pub fn buttons_need_hold() -> bool {
    buttons_need_hold_for(&inputs())
}

pub fn carry_kind() -> CarryKind {
    CarryKind::from_u8(CARRY.load(Ordering::Relaxed))
}

pub fn standby() -> bool {
    STANDBY.load(Ordering::Relaxed)
}

/// The UI reports every screen on / off change.
pub fn set_screen_off(off: bool) {
    SCREEN_OFF.store(off, Ordering::Relaxed);
}

pub fn screen_off() -> bool {
    SCREEN_OFF.load(Ordering::Relaxed)
}

/// The carry service reports its mode and the screen-off-audio switch.
pub fn set_carry(kind: CarryKind, screen_off_audio: bool) {
    CARRY.store(kind as u8, Ordering::Relaxed);
    SCREEN_OFF_AUDIO.store(screen_off_audio, Ordering::Relaxed);
}

pub fn set_standby(on: bool) {
    STANDBY.store(on, Ordering::Relaxed);
}

/// The carry service says how its guarded screen wakes: brightness in percent (0 = the user's) and idle seconds.
pub fn set_carry_guard(brightness_pct: u8, idle_s: u32) {
    CARRY_BRIGHT_PCT.store(brightness_pct.min(100), Ordering::Relaxed);
    CARRY_IDLE_S.store(idle_s.max(5), Ordering::Relaxed);
}

/// Ask for "screen off now" with the next guard event (entering School Carry Mode, standby, screen-off audio).
pub fn request_sleep() {
    SLEEP_REQUEST.store(true, Ordering::Relaxed);
}

/// The UI takes the request when it applies the guard.
pub fn take_sleep_request() -> bool {
    SLEEP_REQUEST.swap(false, Ordering::Relaxed)
}

/// The guard right now, from the globals (what the UI applies on `Event::Standby`, `Event::Carry`, `Event::Lecture`).
pub fn current_guard() -> Option<ScreenGuard> {
    let pct = CARRY_BRIGHT_PCT.load(Ordering::Relaxed);
    let brightness = (pct > 0).then(|| (pct as f32 / 100.0).clamp(0.05, 1.0));
    let default_cfg = SchoolConfig::default();
    screen_guard(
        CONFIG.get().unwrap_or(&default_cfg),
        brightness,
        Duration::from_secs(CARRY_IDLE_S.load(Ordering::Relaxed) as u64),
    )
}

/// The guard for a given configuration (pure but for the lock inputs).
pub fn screen_guard(
    cfg: &SchoolConfig,
    carry_brightness: Option<f32>,
    carry_idle: Duration,
) -> Option<ScreenGuard> {
    let i = inputs();
    if !guard_active_for(&i) {
        return None;
    }
    if i.carry != CarryKind::Off {
        return Some(ScreenGuard {
            brightness: carry_brightness,
            idle: carry_idle,
        });
    }
    if i.recording {
        return Some(ScreenGuard {
            brightness: Some((cfg.recording_brightness_pct as f32 / 100.0).clamp(0.05, 1.0)),
            idle: Duration::from_secs(cfg.recording_screen_secs.max(5)),
        });
    }
    // Standby: awake until the next sleep; a day is "never" here.
    Some(ScreenGuard {
        brightness: None,
        idle: Duration::from_secs(24 * 3600),
    })
}

/// Tests that touch the globals hold this (the same lock as the call speaker gate: both decide `local_output_allowed`).
#[cfg(test)]
pub(crate) use crate::voice::tts::CALL_GATE_TEST as TEST_LOCK;

/// Tests that touch the globals: set them for the duration of the guard.
#[cfg(test)]
pub(crate) fn test_set(school: bool, allow: bool, carry: CarryKind, screen_off: bool) {
    SCHOOL_ON.store(school, Ordering::Relaxed);
    ALLOW_SOUND.store(allow, Ordering::Relaxed);
    CARRY.store(carry as u8, Ordering::Relaxed);
    SCREEN_OFF.store(screen_off, Ordering::Relaxed);
    SCREEN_OFF_AUDIO.store(false, Ordering::Relaxed);
    STANDBY.store(false, Ordering::Relaxed);
}
