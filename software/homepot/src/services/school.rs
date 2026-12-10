//! School mode: the school mute, the class-recording input lock and the screen guard.
//!
//! * `[school] school_mode` (by hand on the screen / web panel, or the weekday schedule `mon_fri_start`..`mon_fri_end`).
//!   While school mode is on, a class recording runs or School Carry Mode is on, NOTHING may leave the speaker: no voice,
//!   no chime, no alarm tone, no beep, no music. Only `allow_sound_at_school = true` lifts that (never in School Carry Mode).
//! * While a class records: the wake word and every voice trigger are off, the camera is off, and with the screen off the
//!   touchscreen is dead. One click on the knob wakes the screen (touch works while it is awake); a double click drops a
//!   "❓ Confused Here" marker, screen on or off, without waking it. Outside a recording a double click never does that.
//! * The screen guard is what the UI follows while standby, a carry mode or a class recording holds the screen: forced
//!   brightness, a short idle time, and only the knob or POWER may wake it.
//!
//! Every decision is a pure function of [`LockInputs`] and tested without hardware. The few globals are what other parts
//! ask without holding the service (`audio_allowed`, `wake_word_allowed`, `camera_allowed`, `touch_locked`).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use chrono::{Datelike, NaiveTime, Timelike, Weekday};
use serde::{Deserialize, Serialize};

use super::schooltypes::SchoolView;
use super::ServiceState;
use crate::bus::{Bus, Command, Event};
use crate::config::Config;
use crate::knob::KnobPress;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct SchoolConfig {
    /// School mode at start-up (the switch on the screen and in the web panel is remembered and wins).
    pub school_mode: bool,
    /// Strict default: no sound at school.
    pub allow_sound_at_school: bool,
    /// Weekday schedule, `"08:00"`; both empty = no schedule.
    pub mon_fri_start: String,
    pub mon_fri_end: String,
    /// How long the screen stays awake after a knob click while a class records.
    pub recording_screen_secs: u64,
    /// Brightness of that wake-up in percent.
    pub recording_brightness_pct: u8,
}

impl Default for SchoolConfig {
    fn default() -> Self {
        Self {
            school_mode: false,
            allow_sound_at_school: false,
            mon_fri_start: String::new(),
            mon_fri_end: String::new(),
            recording_screen_secs: 15,
            recording_brightness_pct: 30,
        }
    }
}

/// What is remembered across restarts (`state/school.toml`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    manual: Option<bool>,
    allow_sound: Option<bool>,
}

// ---- pure rules ------------------------------------------------------------------------------------------------------

/// Which carry mode is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CarryKind {
    #[default]
    Off,
    /// School Carry Mode: silent "do nothing" bag standby.
    School,
    /// General Carry Mode: travel, speaker and media ready.
    General,
}

impl CarryKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" | "" => Some(Self::Off),
            "school" => Some(Self::School),
            "carry" | "general" => Some(Self::General),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::School => "school",
            Self::General => "carry",
        }
    }
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::School,
            2 => Self::General,
            _ => Self::Off,
        }
    }
}

/// Everything the lock rules look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LockInputs {
    pub school_mode: bool,
    pub allow_sound: bool,
    /// A class lecture recording is running.
    pub recording: bool,
    pub carry: CarryKind,
    pub screen_off: bool,
    /// Carry Mode "screen-off audio": the knob keeps its music job with the screen off.
    pub screen_off_audio: bool,
    /// Standby after one POWER click.
    pub standby: bool,
}

/// May any sound leave the speaker? School mode and class recordings are silent unless sound was explicitly allowed;
/// School Carry Mode is silent whatever the setting says.
pub fn audio_allowed_for(i: &LockInputs) -> bool {
    if i.carry == CarryKind::School {
        return false;
    }
    !(i.school_mode || i.recording) || i.allow_sound
}

/// The wake word and spoken triggers: off while a class records and in School Carry Mode.
pub fn wake_word_allowed_for(i: &LockInputs) -> bool {
    !i.recording && i.carry != CarryKind::School
}

/// The camera: 100 % off while a class records and in both carry modes.
pub fn camera_allowed_for(i: &LockInputs) -> bool {
    !i.recording && i.carry == CarryKind::Off
}

/// Something holds the screen (bag guard): with the screen off only the knob or POWER wakes it.
pub fn guard_active_for(i: &LockInputs) -> bool {
    i.recording || i.carry != CarryKind::Off || i.standby
}

/// Touch is ignored: the screen is off and something guards it.
pub fn touch_locked_for(i: &LockInputs) -> bool {
    i.screen_off && guard_active_for(i)
}

/// Side buttons need a 1.5 s hold: the screen is off in a carry mode.
pub fn buttons_need_hold_for(i: &LockInputs) -> bool {
    i.screen_off && i.carry != CarryKind::Off
}

/// What a press of the knob switch does instead of its normal job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnobOverride {
    /// Nothing special: the knob does its normal job.
    Normal,
    /// Wake the screen (touch works while it is awake).
    Wake,
    /// Drop a "❓ Confused Here" marker. Does not wake the screen.
    Confused,
    /// Do nothing (a bump in the bag).
    Ignore,
}

/// The knob switch under the lock rules. "❓ Confused Here" exists ONLY while a class records.
pub fn knob_override(press: KnobPress, i: &LockInputs) -> KnobOverride {
    if i.recording {
        return match press {
            KnobPress::Double => KnobOverride::Confused,
            KnobPress::Short => KnobOverride::Wake,
            KnobPress::Long => KnobOverride::Ignore,
        };
    }
    if i.standby {
        return if press == KnobPress::Short {
            KnobOverride::Wake
        } else {
            KnobOverride::Ignore
        };
    }
    match i.carry {
        CarryKind::School => match press {
            KnobPress::Short => KnobOverride::Wake,
            // Never a marker outside a recording, and no music to skip in the silent mode.
            KnobPress::Double | KnobPress::Long => KnobOverride::Ignore,
        },
        CarryKind::General if i.screen_off && !i.screen_off_audio => match press {
            KnobPress::Short => KnobOverride::Wake,
            KnobPress::Double | KnobPress::Long => KnobOverride::Ignore,
        },
        _ => KnobOverride::Normal,
    }
}

/// Turning the knob is ignored with the screen off under a guard, except for Carry Mode screen-off audio.
pub fn knob_turn_allowed_for(i: &LockInputs) -> bool {
    !(touch_locked_for(i) && !(i.carry == CarryKind::General && i.screen_off_audio && !i.recording))
}

/// What the screen must do while it is guarded (`None` = the normal display mode rules).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenGuard {
    /// Forced brightness 0.05..=1.0 (`None` = the user's brightness).
    pub brightness: Option<f32>,
    /// Sleeps again after this long without a touch or a knob click.
    pub idle: Duration,
}

fn parse_hm(s: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M").ok()
}

/// Is the weekday schedule on at `now`? Monday to Friday, start inclusive, end exclusive. Bad or empty times = no schedule.
pub fn schedule_active(start: &str, end: &str, now: chrono::NaiveDateTime) -> bool {
    let (Some(a), Some(b)) = (parse_hm(start), parse_hm(end)) else {
        return false;
    };
    if matches!(now.weekday(), Weekday::Sat | Weekday::Sun) || a >= b {
        return false;
    }
    let t = NaiveTime::from_hms_opt(now.hour(), now.minute(), 0).unwrap_or(a);
    t >= a && t < b
}

/// School mode from the switch and the schedule: the switch wins until the schedule next changes.
pub fn school_mode_on(manual: Option<bool>, scheduled: bool) -> bool {
    manual.unwrap_or(scheduled)
}

// ---- globals (what the audio path, the wake word, the camera and the UI ask) -------------------------------------------

static SCHOOL_ON: AtomicBool = AtomicBool::new(false);
static ALLOW_SOUND: AtomicBool = AtomicBool::new(false);
static CARRY: AtomicU8 = AtomicU8::new(0);
static SCREEN_OFF: AtomicBool = AtomicBool::new(false);
static SCREEN_OFF_AUDIO: AtomicBool = AtomicBool::new(false);
static STANDBY: AtomicBool = AtomicBool::new(false);
/// Carry guard: wake brightness in percent (0 = the user's brightness) and the idle seconds.
static CARRY_BRIGHT_PCT: AtomicU8 = AtomicU8::new(0);
static CARRY_IDLE_S: AtomicU32 = AtomicU32::new(18);
/// The next guard change must turn the screen off at once.
static SLEEP_REQUEST: AtomicBool = AtomicBool::new(false);
static CONFIG: OnceLock<SchoolConfig> = OnceLock::new();

/// The lock inputs as they are right now.
pub fn inputs() -> LockInputs {
    LockInputs {
        school_mode: SCHOOL_ON.load(Ordering::Relaxed),
        allow_sound: ALLOW_SOUND.load(Ordering::Relaxed),
        recording: super::lectures::recording(),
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

// ---- service ---------------------------------------------------------------------------------------------------------

pub struct SchoolService {
    bus: Bus,
    pub cfg: SchoolConfig,
    saved: Mutex<Saved>,
    scheduled: AtomicBool,
}

impl SchoolService {
    pub fn new_in(bus: Bus, config: &Config) -> Self {
        let cfg: SchoolConfig = config.section("school");
        let _ = CONFIG.set(cfg.clone());
        let saved: Saved = crate::config::load_state("school");
        let svc = Self {
            bus,
            cfg,
            saved: Mutex::new(saved),
            scheduled: AtomicBool::new(false),
        };
        svc.apply();
        svc
    }

    #[cfg(test)]
    fn for_test(bus: Bus, cfg: SchoolConfig) -> Self {
        Self {
            bus,
            cfg,
            saved: Mutex::new(Saved::default()),
            scheduled: AtomicBool::new(false),
        }
    }

    fn manual(&self) -> Option<bool> {
        let saved = self.saved.lock().unwrap().manual;
        saved.or(self.cfg.school_mode.then_some(true))
    }

    fn allow_sound(&self) -> bool {
        self.saved
            .lock()
            .unwrap()
            .allow_sound
            .unwrap_or(self.cfg.allow_sound_at_school)
    }

    /// Push the present state into the globals. Returns the new view.
    fn apply(&self) -> SchoolView {
        let scheduled = self.scheduled.load(Ordering::Relaxed);
        let on = school_mode_on(self.manual(), scheduled);
        SCHOOL_ON.store(on, Ordering::Relaxed);
        ALLOW_SOUND.store(self.allow_sound(), Ordering::Relaxed);
        self.view()
    }

    pub fn view(&self) -> SchoolView {
        let i = inputs();
        SchoolView {
            school_mode: i.school_mode,
            manual: self.manual().unwrap_or(false),
            scheduled: self.scheduled.load(Ordering::Relaxed),
            allow_sound: i.allow_sound,
            audio_muted: !audio_allowed_for(&i),
        }
    }

    pub fn emit(&self) {
        self.bus.emit(Event::School(self.view()));
    }

    fn persist(&self) {
        if let Err(e) = crate::config::save_state("school", &*self.saved.lock().unwrap()) {
            tracing::warn!("school: state not saved: {e:#}");
        }
    }

    /// The switch on the screen / web panel.
    pub fn set_school_mode(&self, on: bool) -> SchoolView {
        self.saved.lock().unwrap().manual = Some(on);
        self.persist();
        let v = self.apply();
        self.emit();
        v
    }

    pub fn set_allow_sound(&self, on: bool) -> SchoolView {
        self.saved.lock().unwrap().allow_sound = Some(on);
        self.persist();
        let v = self.apply();
        self.emit();
        v
    }

    /// Follow the weekday schedule. When the schedule flips, the switch made by hand is forgotten, so school mode
    /// comes on in the morning and goes off in the afternoon without help. Returns true when school mode changed.
    pub fn tick_schedule(&self, now: chrono::NaiveDateTime) -> bool {
        let scheduled = schedule_active(&self.cfg.mon_fri_start, &self.cfg.mon_fri_end, now);
        let was = self.scheduled.swap(scheduled, Ordering::Relaxed);
        let before = SCHOOL_ON.load(Ordering::Relaxed);
        if was != scheduled {
            let mut s = self.saved.lock().unwrap();
            if s.manual.is_some() {
                s.manual = None;
                drop(s);
                self.persist();
            }
        }
        self.apply();
        before != SCHOOL_ON.load(Ordering::Relaxed)
    }
}

/// Stop whatever is audible the moment the mute comes on (music, an alarm song).
fn silence_now(st: &ServiceState) {
    st.music.pause_for_mute();
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let mut events = st.bus.subscribe();
    let mut commands = st.bus.subscribe_commands();
    rt.spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        let mut tick = tokio::time::interval(Duration::from_secs(20));
        let mut was_muted = !audio_allowed();
        loop {
            let mut changed = false;
            tokio::select! {
                _ = tick.tick() => {
                    if st.school.tick_schedule(chrono::Local::now().naive_local()) {
                        let on = st.school.view().school_mode;
                        st.bus.emit(Event::Toast(if on { "School mode on: silent".into() } else { "School mode off".into() }));
                        changed = true;
                    }
                }
                cmd = commands.recv() => match cmd {
                    Ok(Command::SetSchoolMode(on)) => { st.school.set_school_mode(on); changed = true; }
                    Ok(Command::SetAllowSchoolSound(on)) => { st.school.set_allow_sound(on); changed = true; }
                    Ok(Command::UiReady) => st.school.emit(),
                    Ok(Command::Quit) => break,
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
                ev = events.recv() => match ev {
                    // A class recording or a carry mode started or stopped: the mute may have changed.
                    Ok(Event::Lecture(_)) | Ok(Event::Carry(_)) => changed = true,
                    // Music that starts while muted (an alarm song, a voice command typed in) is stopped at once.
                    Ok(Event::Playing(true)) if !audio_allowed() => silence_now(&st),
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
            }
            let muted = !audio_allowed();
            if muted && !was_muted {
                silence_now(&st);
            }
            if changed || muted != was_muted {
                st.school.emit();
            }
            was_muted = muted;
        }
    });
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::tts::{local_output_allowed, LocalSound};

    fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> chrono::NaiveDateTime {
        chrono::NaiveDate::from_ymd_opt(y, m, d)
            .unwrap()
            .and_hms_opt(h, min, 0)
            .unwrap()
    }

    fn rec() -> LockInputs {
        LockInputs {
            recording: true,
            ..Default::default()
        }
    }

    #[test]
    fn school_mode_mutes_everything_and_only_the_explicit_setting_lifts_it() {
        let school = LockInputs {
            school_mode: true,
            ..Default::default()
        };
        assert!(!audio_allowed_for(&school));
        assert!(audio_allowed_for(&LockInputs {
            allow_sound: true,
            ..school
        }));
        assert!(
            audio_allowed_for(&LockInputs::default()),
            "at home nothing is muted"
        );
        // A class recording mutes too, even with school mode off.
        assert!(!audio_allowed_for(&rec()));
        assert!(audio_allowed_for(&LockInputs {
            allow_sound: true,
            ..rec()
        }));
        // School Carry Mode is silent whatever the setting says.
        assert!(!audio_allowed_for(&LockInputs {
            carry: CarryKind::School,
            allow_sound: true,
            ..Default::default()
        }));
        // General Carry Mode is speaker-ready.
        assert!(audio_allowed_for(&LockInputs {
            carry: CarryKind::General,
            ..Default::default()
        }));
    }

    #[test]
    fn the_speaker_gate_refuses_voice_chime_and_alarm_at_school() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        test_set(true, false, CarryKind::Off, false);
        for kind in [LocalSound::Speech, LocalSound::Chime, LocalSound::Alarm] {
            assert!(
                !local_output_allowed(kind),
                "{kind:?} must be silent at school"
            );
        }
        let before = crate::voice::tts::blocked_playbacks();
        crate::voice::tts::play_chime();
        crate::voice::tts::play_alarm_tone();
        assert_eq!(
            crate::voice::tts::blocked_playbacks(),
            before + 2,
            "both sounds were refused, none was played"
        );
        // allow_sound_at_school = true lifts the mute.
        test_set(true, true, CarryKind::Off, false);
        for kind in [LocalSound::Speech, LocalSound::Chime, LocalSound::Alarm] {
            assert!(local_output_allowed(kind));
        }
        test_set(false, false, CarryKind::Off, false);
        assert!(local_output_allowed(LocalSound::Speech));
    }

    #[test]
    fn the_service_switch_drives_the_gate_and_the_view() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        test_set(false, false, CarryKind::Off, false);
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let svc = SchoolService::for_test(bus, SchoolConfig::default());
        svc.saved.lock().unwrap().manual = Some(true);
        let v = svc.apply();
        assert!(v.school_mode && v.audio_muted && !v.allow_sound);
        assert!(!audio_allowed());
        svc.saved.lock().unwrap().allow_sound = Some(true);
        let v = svc.apply();
        assert!(v.school_mode && !v.audio_muted && v.allow_sound);
        assert!(audio_allowed());
        svc.emit();
        assert!(matches!(rx.try_recv(), Ok(Event::School(v)) if v.school_mode));
        test_set(false, false, CarryKind::Off, false);
    }

    #[test]
    fn recording_lock_camera_wake_word_and_touch() {
        let on = rec();
        assert!(
            !camera_allowed_for(&on),
            "camera is 100 % off while recording"
        );
        assert!(
            !wake_word_allowed_for(&on),
            "the wake word is off while recording"
        );
        assert!(
            camera_allowed_for(&LockInputs::default())
                && wake_word_allowed_for(&LockInputs::default())
        );
        // Touch: dead with the screen off, alive while it is awake.
        assert!(touch_locked_for(&LockInputs {
            screen_off: true,
            ..on
        }));
        assert!(!touch_locked_for(&LockInputs {
            screen_off: false,
            ..on
        }));
        // Without a recording or a carry mode a dark screen still wakes on touch.
        assert!(!touch_locked_for(&LockInputs {
            screen_off: true,
            ..Default::default()
        }));
    }

    #[test]
    fn knob_single_click_wakes_and_double_click_marks_only_while_recording() {
        let off = LockInputs {
            screen_off: true,
            ..rec()
        };
        assert_eq!(knob_override(KnobPress::Short, &off), KnobOverride::Wake);
        // The marker works with the screen off and is not a wake-up.
        assert_eq!(
            knob_override(KnobPress::Double, &off),
            KnobOverride::Confused
        );
        assert_ne!(knob_override(KnobPress::Double, &off), KnobOverride::Wake);
        assert_eq!(
            knob_override(
                KnobPress::Double,
                &LockInputs {
                    screen_off: false,
                    ..rec()
                }
            ),
            KnobOverride::Confused
        );
        // After the wake-up the screen is on: touch is unlocked.
        assert!(!touch_locked_for(&LockInputs {
            screen_off: false,
            ..rec()
        }));
        // School Carry Mode without a recording: never a marker.
        for screen_off in [true, false] {
            let carry = LockInputs {
                carry: CarryKind::School,
                screen_off,
                ..Default::default()
            };
            assert_eq!(
                knob_override(KnobPress::Double, &carry),
                KnobOverride::Ignore
            );
            assert_eq!(knob_override(KnobPress::Short, &carry), KnobOverride::Wake);
        }
        // A recording inside School Carry Mode: the marker is back.
        let both = LockInputs {
            carry: CarryKind::School,
            screen_off: true,
            recording: true,
            ..Default::default()
        };
        assert_eq!(
            knob_override(KnobPress::Double, &both),
            KnobOverride::Confused
        );
        // No recording, no carry mode: nothing special, and certainly no marker.
        for press in [KnobPress::Short, KnobPress::Double, KnobPress::Long] {
            assert_eq!(
                knob_override(press, &LockInputs::default()),
                KnobOverride::Normal
            );
        }
        // General Carry Mode never marks either.
        for (screen_off, audio) in [(true, false), (true, true), (false, false)] {
            let i = LockInputs {
                carry: CarryKind::General,
                screen_off,
                screen_off_audio: audio,
                ..Default::default()
            };
            assert_ne!(knob_override(KnobPress::Double, &i), KnobOverride::Confused);
        }
    }

    #[test]
    fn bag_guard_in_the_carry_modes() {
        for carry in [CarryKind::School, CarryKind::General] {
            let dark = LockInputs {
                carry,
                screen_off: true,
                ..Default::default()
            };
            assert!(
                touch_locked_for(&dark),
                "{carry:?}: touch ignored with the screen off"
            );
            assert!(
                buttons_need_hold_for(&dark),
                "{carry:?}: side buttons need the long hold"
            );
            let lit = LockInputs {
                screen_off: false,
                ..dark
            };
            assert!(!touch_locked_for(&lit) && !buttons_need_hold_for(&lit));
            assert!(!camera_allowed_for(&dark));
        }
        assert!(!wake_word_allowed_for(&LockInputs {
            carry: CarryKind::School,
            ..Default::default()
        }));
        assert!(
            wake_word_allowed_for(&LockInputs {
                carry: CarryKind::General,
                ..Default::default()
            }),
            "hands-free Dexa stays in Carry Mode"
        );
        // Screen-off audio keeps the knob's music job; otherwise a dark Carry Mode screen is woken by one click.
        let audio = LockInputs {
            carry: CarryKind::General,
            screen_off: true,
            screen_off_audio: true,
            ..Default::default()
        };
        assert_eq!(
            knob_override(KnobPress::Short, &audio),
            KnobOverride::Normal
        );
        assert!(knob_turn_allowed_for(&audio));
        let plain = LockInputs {
            screen_off_audio: false,
            ..audio
        };
        assert_eq!(knob_override(KnobPress::Short, &plain), KnobOverride::Wake);
        assert!(!knob_turn_allowed_for(&plain));
        assert!(knob_turn_allowed_for(&LockInputs::default()));
    }

    #[test]
    fn standby_is_woken_by_one_knob_click() {
        let s = LockInputs {
            standby: true,
            screen_off: true,
            ..Default::default()
        };
        assert_eq!(knob_override(KnobPress::Short, &s), KnobOverride::Wake);
        assert!(touch_locked_for(&s));
    }

    #[test]
    fn weekday_schedule() {
        // 2026-12-09 is a Wednesday, 2026-12-12 a Saturday.
        assert!(schedule_active("08:00", "15:30", at(2026, 12, 9, 8, 0)));
        assert!(schedule_active("08:00", "15:30", at(2026, 12, 9, 15, 29)));
        assert!(!schedule_active("08:00", "15:30", at(2026, 12, 9, 15, 30)));
        assert!(!schedule_active("08:00", "15:30", at(2026, 12, 9, 7, 59)));
        assert!(
            !schedule_active("08:00", "15:30", at(2026, 12, 12, 10, 0)),
            "not at the weekend"
        );
        assert!(!schedule_active("", "", at(2026, 12, 9, 10, 0)));
        assert!(!schedule_active("15:30", "08:00", at(2026, 12, 9, 10, 0)));
        assert!(
            school_mode_on(None, true)
                && !school_mode_on(Some(false), true)
                && school_mode_on(Some(true), false)
        );
    }

    #[test]
    fn the_schedule_turns_school_mode_on_and_forgets_the_hand_switch_when_it_flips() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        test_set(false, false, CarryKind::Off, false);
        let cfg = SchoolConfig {
            mon_fri_start: "08:00".into(),
            mon_fri_end: "15:30".into(),
            ..Default::default()
        };
        let svc = SchoolService::for_test(Bus::new(), cfg);
        assert!(svc.tick_schedule(at(2026, 12, 9, 9, 0)));
        assert!(svc.view().school_mode && svc.view().scheduled);
        // Switched off by hand during a free period: stays off until the schedule changes.
        svc.saved.lock().unwrap().manual = Some(false);
        svc.apply();
        assert!(!svc.view().school_mode);
        assert!(!svc.tick_schedule(at(2026, 12, 9, 10, 0)));
        assert!(!svc.view().school_mode);
        svc.tick_schedule(at(2026, 12, 9, 16, 0));
        assert!(!svc.view().school_mode && svc.saved.lock().unwrap().manual.is_none());
        test_set(false, false, CarryKind::Off, false);
    }

    #[test]
    fn the_screen_guard_follows_recording_carry_and_standby() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        test_set(false, false, CarryKind::Off, false);
        let cfg = SchoolConfig::default();
        assert_eq!(screen_guard(&cfg, None, Duration::from_secs(18)), None);
        test_set(false, false, CarryKind::School, true);
        let g = screen_guard(&cfg, Some(0.30), Duration::from_secs(18)).unwrap();
        assert_eq!(g.brightness, Some(0.30));
        assert_eq!(g.idle, Duration::from_secs(18));
        test_set(false, false, CarryKind::Off, false);
        set_standby(true);
        assert!(screen_guard(&cfg, None, Duration::from_secs(18)).is_some());
        set_standby(false);
    }
}
