//! Presence radar (HLK-LD2410C): who is in the room, how far away, and what the automations do about it.
//!
//! Hardware: the OUT pin (presence, `[radar] out_gpio`) and optionally the UART report stream
//! (`uart_device`, 256000 baud) with moving / stationary distance and energy. A missing UART means
//! OUT-only; a missing GPIO chip means no radar at all and every automation sits idle.
//!
//! The parts, all pure and tested without hardware:
//! * [`Ld2410Parser`] and [`filter_frame`]     report frames -> filtered readings
//! * [`PresenceDebouncer`]                     OUT high >= 1.2 s = present, low for `hold_away_secs` = away
//! * [`route`]                                 what each [`TargetKind`] is allowed to trigger
//! * the automations                           [`camera_should_sleep`], [`distance_mode`], [`FollowMe`],
//!   [`meeting_should_stop`], [`should_hold_notifications`], [`StillnessTracker`], [`bed_check_due`],
//!   [`BreakNudger`], [`dark_wake_action`], [`adaptive_gain`]
//! * [`RadarBrain`]                            puts them together: inputs in, a list of [`Act`]s out
//!
//! The camera is only asked once per visit what it sees (`verify.request`, answered by `vision.py`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::bus::{Command, Event, Ringing, VoiceState};
pub use crate::bus::{RadarTarget, TargetKind};
use crate::config::Config;
use crate::services::ServiceState;

// ------------------------------------------------------------------ config

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct RadarConfig {
    pub enabled: bool,
    pub out_gpio: u32,
    pub uart_device: String,
    pub uart_baud: u32,
    pub max_distance_cm: u32,
    /// Range gates (distance / 75 cm) to ignore, e.g. a fan or a curtain.
    pub ignored_gates: Vec<u32>,
    pub hold_away_secs: u64,
    pub verify_with_camera: bool,
    pub camera_gate: bool,
    pub dark_wake: bool,
    /// Sleep the screen (not the saved display mode) when the desk has been empty for two minutes.
    pub desk_sleep: bool,
    pub distance_ui: bool,
    pub follow_me_music: bool,
    pub meeting_auto_stop: bool,
    pub hold_notifications: bool,
    pub sleep_sound_auto_off: bool,
    pub bed_check: bool,
    pub break_nudger: bool,
    pub adaptive_volume: bool,
    pub pet_log: bool,
}

impl Default for RadarConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            out_gpio: 16,
            uart_device: "/dev/ttyAMA0".into(),
            uart_baud: 256_000,
            max_distance_cm: 300,
            ignored_gates: Vec::new(),
            hold_away_secs: 45,
            verify_with_camera: true,
            camera_gate: true,
            dark_wake: true,
            desk_sleep: true,
            distance_ui: true,
            follow_me_music: true,
            meeting_auto_stop: true,
            hold_notifications: true,
            sleep_sound_auto_off: true,
            bed_check: true,
            break_nudger: true,
            adaptive_volume: false,
            pet_log: true,
        }
    }
}

/// The automation switches. Defaults come from `[radar]`; changes from the web panel are saved in
/// `<data_dir>/state/radar_toggles.json` and win.
pub const TOGGLE_KEYS: [&str; 12] = [
    "camera_gate",
    "dark_wake",
    "desk_sleep",
    "distance_ui",
    "follow_me_music",
    "meeting_auto_stop",
    "hold_notifications",
    "sleep_sound_auto_off",
    "bed_check",
    "break_nudger",
    "adaptive_volume",
    "pet_log",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toggles(pub BTreeMap<String, bool>);

impl Toggles {
    pub fn from_config(c: &RadarConfig) -> Self {
        let v = [
            c.camera_gate,
            c.dark_wake,
            c.desk_sleep,
            c.distance_ui,
            c.follow_me_music,
            c.meeting_auto_stop,
            c.hold_notifications,
            c.sleep_sound_auto_off,
            c.bed_check,
            c.break_nudger,
            c.adaptive_volume,
            c.pet_log,
        ];
        Self(TOGGLE_KEYS.iter().map(|k| k.to_string()).zip(v).collect())
    }

    pub fn get(&self, key: &str) -> bool {
        self.0.get(key).copied().unwrap_or(false)
    }

    /// Only known keys can be set.
    pub fn set(&mut self, key: &str, on: bool) -> bool {
        match self.0.get_mut(key) {
            Some(v) => {
                *v = on;
                true
            }
            None => false,
        }
    }
}

// ------------------------------------------------------------------ LD2410C frames

/// One basic-target report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    /// 0 none, 1 moving, 2 stationary, 3 both.
    pub state: u8,
    pub moving: RadarTarget,
    pub stationary: RadarTarget,
}

const HEADER: [u8; 4] = [0xF4, 0xF3, 0xF2, 0xF1];
const FOOTER: [u8; 4] = [0xF8, 0xF7, 0xF6, 0xF5];
/// Report frames are about 13 bytes of data; anything much bigger is garbage.
const MAX_DATA_LEN: usize = 64;

/// Byte-stream parser: `F4 F3 F2 F1 <len LE u16> <data> F8 F7 F6 F5`, data type `0x02` = basic target.
/// It resyncs after garbage and copes with frames split over several reads.
#[derive(Debug, Default)]
pub struct Ld2410Parser {
    buf: Vec<u8>,
}

impl Ld2410Parser {
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Frame> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        loop {
            // Throw away everything before the next header (keep a possible partial header at the end).
            match self.buf.windows(4).position(|w| w == HEADER) {
                Some(0) => {}
                Some(n) => {
                    self.buf.drain(..n);
                }
                None => {
                    let keep = self.buf.len().min(3);
                    let drop = self.buf.len() - keep;
                    self.buf.drain(..drop);
                    break;
                }
            }
            if self.buf.len() < 6 {
                break;
            }
            let len = u16::from_le_bytes([self.buf[4], self.buf[5]]) as usize;
            if len == 0 || len > MAX_DATA_LEN {
                self.buf.drain(..1); // not a real header: look further
                continue;
            }
            let total = 6 + len + 4;
            if self.buf.len() < total {
                break; // wait for the rest
            }
            if self.buf[6 + len..total] != FOOTER {
                self.buf.drain(..1);
                continue;
            }
            if let Some(frame) = parse_data(&self.buf[6..6 + len]) {
                out.push(frame);
            }
            self.buf.drain(..total);
        }
        out
    }
}

fn parse_data(d: &[u8]) -> Option<Frame> {
    // type 0x02, head 0xAA, state, moving (dist u16, energy), stationary (dist u16, energy), detect dist u16, tail 0x55 0x00
    if d.len() < 11 || d[0] != 0x02 || d[1] != 0xAA {
        return None;
    }
    let target = |i: usize| RadarTarget {
        distance_cm: u16::from_le_bytes([d[i], d[i + 1]]),
        energy: d[i + 2],
    };
    Some(Frame {
        state: d[2],
        moving: target(3),
        stationary: target(6),
    })
}

/// The targets of one frame that are real: reported by the state byte, inside `max_distance_cm` and not
/// in an ignored gate (gate = distance / 75 cm).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Reading {
    pub moving: Option<RadarTarget>,
    pub stationary: Option<RadarTarget>,
}

impl Reading {
    pub fn present(&self) -> bool {
        self.moving.is_some() || self.stationary.is_some()
    }

    /// Distance of the nearest target.
    pub fn nearest_cm(&self) -> Option<u32> {
        [self.moving, self.stationary]
            .into_iter()
            .flatten()
            .map(|t| t.distance_cm as u32)
            .min()
    }
}

pub fn gate_of(distance_cm: u16) -> u32 {
    distance_cm as u32 / 75
}

pub fn filter_frame(f: &Frame, max_distance_cm: u32, ignored_gates: &[u32]) -> Reading {
    let keep = |t: RadarTarget| {
        (t.distance_cm as u32 <= max_distance_cm
            && !ignored_gates.contains(&gate_of(t.distance_cm)))
        .then_some(t)
    };
    Reading {
        moving: (f.state & 1 != 0).then(|| keep(f.moving)).flatten(),
        stationary: (f.state & 2 != 0).then(|| keep(f.stationary)).flatten(),
    }
}

// ------------------------------------------------------------------ presence debounce

/// Presence only after the signal was high for 1.2 s; away only after it was low for `hold_away`.
#[derive(Debug, Clone)]
pub struct PresenceDebouncer {
    present: bool,
    high_since: Option<Instant>,
    low_since: Option<Instant>,
    hold_away: Duration,
}

pub const PRESENT_AFTER: Duration = Duration::from_millis(1200);

impl PresenceDebouncer {
    pub fn new(hold_away_secs: u64) -> Self {
        Self {
            present: false,
            high_since: None,
            low_since: None,
            hold_away: Duration::from_secs(hold_away_secs),
        }
    }

    /// Feed the raw level; returns the new state when it changes.
    pub fn update(&mut self, raw_high: bool, now: Instant) -> Option<bool> {
        if raw_high {
            self.low_since = None;
            let since = *self.high_since.get_or_insert(now);
            if !self.present && now.duration_since(since) >= PRESENT_AFTER {
                self.present = true;
                return Some(true);
            }
        } else {
            self.high_since = None;
            let since = *self.low_since.get_or_insert(now);
            if self.present && now.duration_since(since) >= self.hold_away {
                self.present = false;
                return Some(false);
            }
        }
        None
    }

    /// How long the raw signal has been low (zero while high).
    pub fn empty_for(&self, now: Instant) -> Duration {
        self.low_since
            .map_or(Duration::ZERO, |t| now.duration_since(t))
    }
}

// ------------------------------------------------------------------ what each kind may trigger

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Routing {
    pub wake: bool,
    pub face_gestures: bool,
    pub greeting: bool,
    pub follow_me_resume: bool,
    pub release_notifications: bool,
    pub desk_timer: bool,
    pub away_alert: bool,
    pub pet_log: bool,
    pub night_clock: bool,
    pub bedside_sleep: bool,
    /// The heavy camera work may rest.
    pub camera_sleep: bool,
}

pub fn route(kind: TargetKind) -> Routing {
    match kind {
        TargetKind::Person => Routing {
            wake: true,
            face_gestures: true,
            greeting: true,
            follow_me_resume: true,
            release_notifications: true,
            desk_timer: true,
            away_alert: true,
            ..Default::default()
        },
        TargetKind::Dog | TargetKind::Cat => Routing {
            pet_log: true,
            camera_sleep: true,
            ..Default::default()
        },
        TargetKind::Other | TargetKind::Empty => Routing {
            camera_sleep: true,
            ..Default::default()
        },
        TargetKind::UnknownDark => Routing {
            night_clock: true,
            bedside_sleep: true,
            camera_sleep: true,
            ..Default::default()
        },
    }
}

pub fn kind_name(kind: TargetKind) -> &'static str {
    match kind {
        TargetKind::Empty => "empty",
        TargetKind::Person => "person",
        TargetKind::Dog => "dog",
        TargetKind::Cat => "cat",
        TargetKind::Other => "other",
        TargetKind::UnknownDark => "unknown_dark",
    }
}

/// The camera's answer (`vision.py` writes these names).
pub fn parse_kind(text: &str) -> Option<TargetKind> {
    Some(match text.trim() {
        "person" => TargetKind::Person,
        "dog" => TargetKind::Dog,
        "cat" => TargetKind::Cat,
        "other" => TargetKind::Other,
        "unknown_dark" => TargetKind::UnknownDark,
        _ => return None,
    })
}

// ------------------------------------------------------------------ automations (pure)

/// Camera power gate: heavy computer vision rests while nobody (or only a pet / thing) is there.
pub fn camera_should_sleep(enabled: bool, present: bool, kind: Option<TargetKind>) -> bool {
    enabled && (!present || kind.is_some_and(|k| route(k).camera_sleep))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DistanceMode {
    /// Someone far away: big clock.
    Glance,
    #[default]
    Normal,
    /// Someone at arm's length: touch controls.
    Touch,
}

pub const GLANCE_ABOVE_CM: u32 = 150;
pub const TOUCH_BELOW_CM: u32 = 60;
const DISTANCE_HYSTERESIS_CM: u32 = 10;

/// Distance-aware UI with a little hysteresis so it does not flicker at the limits.
pub fn distance_mode(prev: DistanceMode, distance_cm: Option<u32>) -> DistanceMode {
    let Some(d) = distance_cm else {
        return DistanceMode::Normal;
    };
    match prev {
        DistanceMode::Glance if d > GLANCE_ABOVE_CM - DISTANCE_HYSTERESIS_CM => {
            DistanceMode::Glance
        }
        DistanceMode::Touch if d < TOUCH_BELOW_CM + DISTANCE_HYSTERESIS_CM => DistanceMode::Touch,
        _ if d > GLANCE_ABOVE_CM => DistanceMode::Glance,
        _ if d < TOUCH_BELOW_CM => DistanceMode::Touch,
        _ => DistanceMode::Normal,
    }
}

/// Hold non-urgent notifications while the radar works and nobody is within 150 cm.
pub fn should_hold_notifications(
    enabled: bool,
    radar_online: bool,
    present: bool,
    distance_cm: Option<u32>,
) -> bool {
    enabled && radar_online && !(present && distance_cm.is_some_and(|d| d < GLANCE_ABOVE_CM))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowAction {
    Pause,
    Resume,
}

/// Follow-me music: pauses when the person leaves, resumes when a person comes back (only what it paused).
#[derive(Debug, Default)]
pub struct FollowMe {
    paused_by_us: bool,
    paused_at: Option<Instant>,
}

/// Music paused by leaving does not restart for someone who comes back hours later.
const FOLLOW_ME_RESUME_WITHIN: Duration = Duration::from_secs(30 * 60);

impl FollowMe {
    pub fn step(
        &mut self,
        present: bool,
        kind: TargetKind,
        playing: bool,
        now: Instant,
    ) -> Option<FollowAction> {
        if !present {
            if playing && !self.paused_by_us {
                self.paused_by_us = true;
                self.paused_at = Some(now);
                return Some(FollowAction::Pause);
            }
            return None;
        }
        if self.paused_by_us && route(kind).follow_me_resume {
            self.paused_by_us = false;
            let fresh = self
                .paused_at
                .take()
                .is_some_and(|t| now.duration_since(t) <= FOLLOW_ME_RESUME_WITHIN);
            if fresh && !playing {
                return Some(FollowAction::Resume);
            }
        }
        if playing {
            // Somebody started the music themselves: not ours to resume any more.
            self.paused_by_us = false;
        }
        None
    }
}

pub const MEETING_EMPTY_STOP: Duration = Duration::from_secs(180);

/// The meeting recorder stops (and summarizes) after 180 s of an empty room.
pub fn meeting_should_stop(enabled: bool, recording: bool, empty_for: Duration) -> bool {
    enabled && recording && empty_for >= MEETING_EMPTY_STOP
}

pub const STILL_FOR: Duration = Duration::from_secs(25 * 60);
/// Turning over in bed is not "awake": movement must last this long to reset the stillness.
const MOVEMENT_RESETS_AFTER: Duration = Duration::from_secs(20);

/// Sleep detector: somebody present and only a stationary target (no walking about) for 25 minutes.
#[derive(Debug, Default)]
pub struct StillnessTracker {
    still_since: Option<Instant>,
    moving_since: Option<Instant>,
    fired: bool,
}

impl StillnessTracker {
    /// `present`: someone is there; `moving`: the radar sees motion. True once, at the 25 minute mark.
    pub fn update(&mut self, present: bool, moving: bool, now: Instant) -> bool {
        if !present {
            *self = Self::default();
            return false;
        }
        if moving {
            let since = *self.moving_since.get_or_insert(now);
            if now.duration_since(since) >= MOVEMENT_RESETS_AFTER {
                self.still_since = None;
                self.fired = false;
            }
        } else {
            self.moving_since = None;
        }
        let since = *self.still_since.get_or_insert(now);
        if !self.fired && now.duration_since(since) >= STILL_FOR {
            self.fired = true;
            return true;
        }
        false
    }
}

pub const BED_CHECK_AFTER: Duration = Duration::from_secs(4 * 60);

/// Anti-oversleep: the alarm was dismissed, a still person is still there some minutes later, and it
/// has not been rung again for this alarm yet.
pub fn bed_check_due(
    dismissed_at: Option<Instant>,
    now: Instant,
    still_present: bool,
    already_rung: bool,
) -> bool {
    !already_rung
        && still_present
        && dismissed_at.is_some_and(|t| now.duration_since(t) >= BED_CHECK_AFTER)
}

pub const BREAK_AFTER: Duration = Duration::from_secs(60 * 60);
const BREAK_RESET_AFTER_AWAY: Duration = Duration::from_secs(5 * 60);

/// Desk break nudge after 60 minutes of continuous presence (a person, at least 5 minutes away resets).
#[derive(Debug, Default)]
pub struct BreakNudger {
    since: Option<Instant>,
    last_present: Option<Instant>,
    nudged_at: Option<Instant>,
}

impl BreakNudger {
    pub fn update(&mut self, person_present: bool, now: Instant) -> bool {
        if person_present {
            self.last_present = Some(now);
            let since = *self.since.get_or_insert(now);
            let due_from = self.nudged_at.unwrap_or(since);
            if now.duration_since(due_from) >= BREAK_AFTER {
                self.nudged_at = Some(now);
                return true;
            }
        } else if self
            .last_present
            .is_none_or(|t| now.duration_since(t) >= BREAK_RESET_AFTER_AWAY)
        {
            *self = Self::default();
        }
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DarkAction {
    None,
    /// Wake the screen as a dim night clock.
    WakeDim,
}

/// The screen sleeps after the desk has been empty this long (the saved display mode is not touched).
pub const DESK_SLEEP_AFTER: Duration = Duration::from_secs(120);

/// Desk sleep: once per absence, when the desk has been empty for `DESK_SLEEP_AFTER`.
/// `already_sent` is true until somebody is back.
pub fn desk_sleep_due(
    enabled: bool,
    present: bool,
    empty_for: Duration,
    already_sent: bool,
) -> bool {
    enabled && !present && !already_sent && empty_for >= DESK_SLEEP_AFTER
}

/// Room brightness (camera mean 0..1) below this is "dark".
pub const DARK_BELOW: f32 = 0.08;

/// Dark-room wake: when someone arrives in a dark room the screen wakes dim, not blinding.
pub fn dark_wake_action(enabled: bool, arrived: bool, lux: Option<f32>) -> DarkAction {
    if enabled && arrived && lux.is_some_and(|l| l < DARK_BELOW) {
        DarkAction::WakeDim
    } else {
        DarkAction::None
    }
}

/// Distance-adaptive voice volume: quieter up close, louder across the room (0.7x .. 1.6x).
pub fn adaptive_gain(distance_cm: Option<u32>) -> f32 {
    let Some(d) = distance_cm else { return 1.0 };
    let t = (d.clamp(60, 300) as f32 - 60.0) / 240.0;
    0.7 + t * 0.9
}

// ------------------------------------------------------------------ the brain

/// What the brain wants done. The service carries these out.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Emit(Event),
    Cmd(Command),
    /// Rest (true) or run (false) the camera's heavy work.
    CameraSleep(bool),
    /// Ask the camera what it sees (once per visit).
    RequestVerify,
    PetLog(TargetKind),
    SleepLog {
        still_minutes: u32,
    },
    /// Hold (true) or release (false) non-urgent notifications.
    HoldNotifications(bool),
    /// The alarm was dismissed but somebody is still in bed.
    RingAgain,
    VoiceGain(f32),
    /// A person at the door of an armed Away mode.
    AwayAlert,
    StopMeeting,
    StopSleepSound,
    Greeting,
}

/// Who and where, as the world sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct Presence {
    pub present: bool,
    pub kind: TargetKind,
    pub confidence: f32,
    pub reading: Reading,
}

impl Default for Presence {
    fn default() -> Self {
        Self {
            present: false,
            kind: TargetKind::Empty,
            confidence: 1.0,
            reading: Reading::default(),
        }
    }
}

/// Hardware sample for one tick.
#[derive(Debug, Clone, Copy, Default)]
pub struct Input {
    /// OUT pin level (None = no pin).
    pub out_high: Option<bool>,
    /// Latest filtered UART report, if one arrived in the last few seconds.
    pub reading: Option<Reading>,
}

const VERIFY_TIMEOUT: Duration = Duration::from_secs(8);
const EMIT_EVERY: Duration = Duration::from_secs(2);
const GREETING_EVERY: Duration = Duration::from_secs(2 * 3600);
const ALARM_DARK_BRIGHTNESS: f32 = 0.1;

pub struct RadarBrain {
    toggles: Toggles,
    online: bool,
    verify_with_camera: bool,
    /// The camera sidecar is on (Face ID / camera setting and not travel mode).
    camera_ok: bool,
    deb: PresenceDebouncer,
    pub presence: Presence,
    verifying_since: Option<Instant>,
    last_emit: Option<Instant>,
    last_sent: Option<(bool, TargetKind, u32)>,
    mode: DistanceMode,
    follow: FollowMe,
    still: StillnessTracker,
    nudger: BreakNudger,
    lux: Option<f32>,
    playing: bool,
    meeting_recording: bool,
    sleep_sound: bool,
    camera_sleep: Option<bool>,
    holding: Option<bool>,
    greeted_at: Option<Instant>,
    alarm_ringing: bool,
    alarm_dismissed_at: Option<Instant>,
    alarm_rung_again: bool,
    sleep_logged: bool,
    desk_sleep_sent: bool,
}

impl RadarBrain {
    pub fn new(cfg: &RadarConfig, toggles: Toggles, online: bool) -> Self {
        Self {
            toggles,
            online,
            verify_with_camera: cfg.verify_with_camera,
            camera_ok: true,
            deb: PresenceDebouncer::new(cfg.hold_away_secs),
            presence: Presence::default(),
            verifying_since: None,
            last_emit: None,
            last_sent: None,
            mode: DistanceMode::Normal,
            follow: FollowMe::default(),
            still: StillnessTracker::default(),
            nudger: BreakNudger::default(),
            lux: None,
            playing: false,
            meeting_recording: false,
            sleep_sound: false,
            camera_sleep: None,
            holding: None,
            greeted_at: None,
            alarm_ringing: false,
            alarm_dismissed_at: None,
            alarm_rung_again: false,
            sleep_logged: false,
            desk_sleep_sent: false,
        }
    }

    pub fn set_toggles(&mut self, t: Toggles) {
        self.toggles = t;
    }

    pub fn distance_mode(&self) -> DistanceMode {
        self.mode
    }

    fn distance(&self) -> Option<u32> {
        self.presence.reading.nearest_cm()
    }

    fn presence_event(&self) -> Event {
        let r = &self.presence.reading;
        Event::RadarPresence {
            present: self.presence.present,
            target: self.presence.kind,
            distance_cm: self.distance().unwrap_or(0),
            moving: r.moving,
            stationary: r.stationary,
            confidence: self.presence.confidence,
        }
    }

    /// Keep the world model in step with what else is going on.
    pub fn on_event(&mut self, ev: &Event, now: Instant) -> Vec<Act> {
        let mut acts = Vec::new();
        match ev {
            Event::Playing(p) => self.playing = *p,
            Event::MeetingState { recording, .. } => self.meeting_recording = *recording,
            Event::SleepSound(kind) => self.sleep_sound = !kind.is_empty(),
            Event::Ringing(r) => {
                let ringing_alarm = matches!(r, Some(Ringing::Alarm { .. }));
                if ringing_alarm && !self.alarm_ringing {
                    self.alarm_rung_again = false;
                    self.alarm_dismissed_at = None;
                }
                if !ringing_alarm && self.alarm_ringing {
                    self.alarm_dismissed_at = Some(now);
                }
                self.alarm_ringing = ringing_alarm;
            }
            Event::Voice(v) if self.toggles.get("adaptive_volume") => {
                acts.push(Act::VoiceGain(
                    if *v == VoiceState::Speaking && self.presence.present {
                        adaptive_gain(self.distance())
                    } else {
                        1.0
                    },
                ));
            }
            _ => {}
        }
        acts
    }

    pub fn set_camera_available(&mut self, on: bool) {
        self.camera_ok = on;
    }

    pub fn on_lux(&mut self, level: f32) {
        self.lux = Some(level);
    }

    /// The camera's answer to "what is it?".
    pub fn on_verify(&mut self, kind: TargetKind, confidence: f32, now: Instant) -> Vec<Act> {
        if self.verifying_since.take().is_none() || !self.presence.present {
            return Vec::new();
        }
        self.resolve(kind, confidence, true, now)
    }

    /// A target was identified (or assumed): start what that kind may trigger.
    fn resolve(
        &mut self,
        kind: TargetKind,
        confidence: f32,
        arrived: bool,
        now: Instant,
    ) -> Vec<Act> {
        self.presence.kind = kind;
        self.presence.confidence = confidence;
        let r = route(kind);
        let mut acts = vec![Act::Emit(self.presence_event())];
        self.last_emit = Some(now);
        if arrived {
            if r.wake {
                acts.push(Act::Emit(Event::WakeScreen));
            }
            if r.night_clock
                || dark_wake_action(self.toggles.get("dark_wake"), true, self.lux)
                    == DarkAction::WakeDim
            {
                acts.push(Act::Emit(Event::WakeScreen));
                acts.push(Act::Cmd(Command::SetBrightness(ALARM_DARK_BRIGHTNESS)));
            }
            if r.greeting
                && self
                    .greeted_at
                    .is_none_or(|t| now.duration_since(t) >= GREETING_EVERY)
                && self.lux.is_none_or(|l| l >= DARK_BELOW)
            {
                self.greeted_at = Some(now);
                acts.push(Act::Greeting);
            }
            if r.away_alert {
                acts.push(Act::AwayAlert);
            }
            if r.pet_log && self.toggles.get("pet_log") {
                acts.push(Act::PetLog(kind));
            }
        }
        if let Some(a) = self.update_camera_gate() {
            acts.push(a);
        }
        acts
    }

    fn update_camera_gate(&mut self) -> Option<Act> {
        let kind =
            (self.verifying_since.is_none() && self.presence.present).then_some(self.presence.kind);
        let verifying = self.verifying_since.is_some();
        let sleep = !verifying
            && camera_should_sleep(self.toggles.get("camera_gate"), self.presence.present, kind);
        if self.camera_sleep == Some(sleep) {
            return None;
        }
        self.camera_sleep = Some(sleep);
        // With the gate switched off the camera must never be held asleep by us.
        Some(Act::CameraSleep(sleep && self.toggles.get("camera_gate")))
    }

    pub fn tick(&mut self, inp: &Input, now: Instant) -> Vec<Act> {
        let mut acts = Vec::new();
        let raw = match inp.reading {
            Some(r) => r.present(),
            None => inp.out_high.unwrap_or(false),
        };
        if let Some(r) = inp.reading {
            self.presence.reading = r;
        } else if !raw {
            self.presence.reading = Reading::default();
        }
        match self.deb.update(raw, now) {
            Some(true) => {
                self.presence.present = true;
                self.sleep_logged = false;
                self.desk_sleep_sent = false;
                if self.verify_with_camera && self.camera_ok {
                    self.verifying_since = Some(now);
                    self.presence.kind = TargetKind::Empty;
                    acts.push(Act::CameraSleep(false));
                    self.camera_sleep = Some(false);
                    acts.push(Act::RequestVerify);
                } else {
                    acts.extend(self.resolve(TargetKind::Person, 0.6, true, now));
                }
            }
            Some(false) => {
                self.presence.present = false;
                self.presence.kind = TargetKind::Empty;
                self.presence.confidence = 1.0;
                self.verifying_since = None;
                self.still = StillnessTracker::default();
                acts.push(Act::Emit(self.presence_event()));
                self.last_emit = Some(now);
                if let Some(a) = self.update_camera_gate() {
                    acts.push(a);
                }
            }
            None => {}
        }
        // The camera did not answer: treat it as a person (radar cannot tell).
        if self
            .verifying_since
            .is_some_and(|t| now.duration_since(t) >= VERIFY_TIMEOUT)
        {
            self.verifying_since = None;
            acts.extend(self.resolve(TargetKind::Person, 0.5, true, now));
        }

        let decided = self.presence.present && self.verifying_since.is_none();
        let kind = self.presence.kind;

        // Distance-aware UI.
        if self.toggles.get("distance_ui") {
            let next = distance_mode(self.mode, if decided { self.distance() } else { None });
            if next != self.mode {
                self.mode = next;
                acts.push(Act::Emit(Event::DistanceUi {
                    glance: next == DistanceMode::Glance,
                    touch: next == DistanceMode::Touch,
                }));
            }
        } else if self.mode != DistanceMode::Normal {
            self.mode = DistanceMode::Normal;
            acts.push(Act::Emit(Event::DistanceUi {
                glance: false,
                touch: false,
            }));
        }

        // Keep the web panel and the UI current while someone is there.
        if decided {
            let key = (
                self.presence.present,
                kind,
                self.distance().unwrap_or(0) / 10,
            );
            let due = self
                .last_emit
                .is_none_or(|t| now.duration_since(t) >= EMIT_EVERY);
            if due && self.last_sent != Some(key) {
                self.last_sent = Some(key);
                self.last_emit = Some(now);
                acts.push(Act::Emit(self.presence_event()));
            }
        }

        // Follow-me music.
        if self.toggles.get("follow_me_music") && self.verifying_since.is_none() {
            match self
                .follow
                .step(self.presence.present, kind, self.playing, now)
            {
                Some(FollowAction::Pause) | Some(FollowAction::Resume) => {
                    acts.push(Act::Cmd(Command::MusicTogglePlay));
                    self.playing = !self.playing;
                }
                None => {}
            }
        }

        // Meeting recorder: stop after 180 s of an empty room.
        if meeting_should_stop(
            self.toggles.get("meeting_auto_stop"),
            self.meeting_recording,
            self.deb.empty_for(now),
        ) {
            self.meeting_recording = false;
            acts.push(Act::StopMeeting);
        }

        // Hold non-urgent notifications until someone is near.
        let hold = should_hold_notifications(
            self.toggles.get("hold_notifications"),
            self.online,
            decided && (route(kind).release_notifications || kind == TargetKind::UnknownDark),
            self.distance(),
        );
        if self.holding != Some(hold) {
            self.holding = Some(hold);
            acts.push(Act::HoldNotifications(hold));
        }

        // Sleep sounds stop after 25 minutes of stillness; a rough sleep entry is kept.
        let bedside = decided && (self.sleep_sound || route(kind).bedside_sleep);
        let moving = self.presence.reading.moving.is_some();
        if self.toggles.get("sleep_sound_auto_off") && self.online {
            let fired = self.still.update(bedside, moving, now);
            if fired && !self.sleep_logged {
                self.sleep_logged = true;
                acts.push(Act::SleepLog {
                    still_minutes: (STILL_FOR.as_secs() / 60) as u32,
                });
                if self.sleep_sound {
                    acts.push(Act::StopSleepSound);
                }
            }
        }

        // Anti-oversleep bed check.
        if self.toggles.get("bed_check") {
            let still_present = decided && self.presence.reading.stationary.is_some() && !moving;
            if bed_check_due(
                self.alarm_dismissed_at,
                now,
                still_present,
                self.alarm_rung_again,
            ) {
                self.alarm_rung_again = true;
                acts.push(Act::RingAgain);
            }
        }

        // Desk sleep: the screen goes to sleep once when nobody has been at the desk for two minutes.
        if desk_sleep_due(
            self.toggles.get("desk_sleep"),
            self.presence.present,
            self.deb.empty_for(now),
            self.desk_sleep_sent,
        ) {
            self.desk_sleep_sent = true;
            acts.push(Act::Emit(Event::ScreenSleep));
        }

        // Desk break nudge.
        if self.toggles.get("break_nudger")
            && self.nudger.update(decided && route(kind).desk_timer, now)
        {
            acts.push(Act::Emit(Event::HealthNudge(
                "You have been at your desk for an hour. Stand up and stretch.".into(),
            )));
        }
        acts
    }
}

// ------------------------------------------------------------------ logs

pub const PET_LOG_MAX: usize = 50;
pub const SLEEP_LOG_MAX: usize = 60;
/// The same pet is logged again only after this long.
const PET_REPEAT: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PetSighting {
    /// "2026-12-09 14:03:11"
    pub time: String,
    /// "dog" | "cat"
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SleepEntry {
    /// "2026-12-09"
    pub date: String,
    /// Rough time the person went still, "23:10".
    pub still_from: String,
    pub still_minutes: u32,
    /// The sleep sound that was stopped ("" = none was playing).
    pub sound: String,
}

pub fn read_list<T: serde::de::DeserializeOwned>(path: &Path) -> Vec<T> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Add one entry to a JSON list file, keeping only the newest `max` (newest first).
pub fn push_capped<T: Serialize + serde::de::DeserializeOwned>(path: &Path, entry: T, max: usize) {
    let mut list: Vec<T> = read_list(path);
    list.insert(0, entry);
    list.truncate(max);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if let Ok(json) = serde_json::to_string_pretty(&list) {
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(tmp, path);
        }
    }
}

pub fn pet_log_path(data_dir: &Path) -> PathBuf {
    data_dir.join("state").join("pet_log.json")
}

pub fn sleep_log_path(data_dir: &Path) -> PathBuf {
    data_dir.join("state").join("sleep_log.json")
}

/// "Last night you were still for about 25 minutes from 23:10." for the morning briefing, if the
/// newest sleep entry is from last night or this morning.
pub fn last_sleep_sentence(data_dir: &Path, today: chrono::NaiveDate) -> Option<String> {
    let entry = read_list::<SleepEntry>(&sleep_log_path(data_dir))
        .into_iter()
        .next()?;
    let date = chrono::NaiveDate::parse_from_str(&entry.date, "%Y-%m-%d").ok()?;
    let age = (today - date).num_days();
    (0..=1).contains(&age).then(|| {
        format!(
            "The radar saw you settle down at {} last night.",
            entry.still_from
        )
    })
}

// ------------------------------------------------------------------ service

#[derive(Debug, Default, Clone)]
struct Shared {
    present: bool,
    kind: TargetKind,
    confidence: f32,
    reading: Reading,
    mode: DistanceMode,
}

pub struct RadarService {
    pub cfg: RadarConfig,
    data_dir: PathBuf,
    toggles: Mutex<Toggles>,
    shared: Mutex<Shared>,
    online: AtomicBool,
    uart: AtomicBool,
    suspended: AtomicBool,
    verify: Mutex<Option<(TargetKind, f32)>>,
    lux: Mutex<Option<f32>>,
    last_pet: Mutex<Option<Instant>>,
    bus: crate::bus::Bus,
}

impl RadarService {
    pub fn new_in(bus: crate::bus::Bus, config: &Config, data_dir: &Path) -> Self {
        let cfg: RadarConfig = config.section("radar");
        let mut toggles = Toggles::from_config(&cfg);
        let saved: BTreeMap<String, bool> =
            std::fs::read_to_string(data_dir.join("state").join("radar_toggles.json"))
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
        for (k, v) in saved {
            toggles.set(&k, v);
        }
        Self {
            cfg,
            data_dir: data_dir.to_owned(),
            toggles: Mutex::new(toggles),
            shared: Mutex::new(Shared {
                confidence: 1.0,
                ..Default::default()
            }),
            online: AtomicBool::new(false),
            uart: AtomicBool::new(false),
            suspended: AtomicBool::new(false),
            verify: Mutex::new(None),
            lux: Mutex::new(None),
            last_pet: Mutex::new(None),
            bus,
        }
    }

    pub fn toggles(&self) -> Toggles {
        self.toggles.lock().unwrap().clone()
    }

    pub fn set_toggle(&self, key: &str, on: bool) -> anyhow::Result<()> {
        let snapshot = {
            let mut t = self.toggles.lock().unwrap();
            anyhow::ensure!(t.set(key, on), "unknown radar setting: {key}");
            t.0.clone()
        };
        let path = self.data_dir.join("state").join("radar_toggles.json");
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_string(&snapshot)?)?;
        // Releasing the hold at once when its switch goes off.
        if key == "hold_notifications" && !on {
            self.bus.hold_notifications(false);
        }
        Ok(())
    }

    pub fn online(&self) -> bool {
        self.online.load(Ordering::Relaxed)
    }

    /// Travel mode switches the radar off completely.
    pub fn set_suspended(&self, on: bool) {
        self.suspended.store(on, Ordering::Relaxed);
        if on {
            self.bus.hold_notifications(false);
        }
    }

    /// `vision.py` answered a `verify.request`.
    pub fn on_verify(&self, kind: TargetKind, score: f32) {
        *self.verify.lock().unwrap() = Some((kind, score));
    }

    pub fn on_lux(&self, level: f32) {
        *self.lux.lock().unwrap() = Some(level);
    }

    pub fn pet_log(&self) -> Vec<PetSighting> {
        read_list(&pet_log_path(&self.data_dir))
    }

    pub fn sleep_log(&self) -> Vec<SleepEntry> {
        read_list(&sleep_log_path(&self.data_dir))
    }

    fn log_pet(&self, kind: TargetKind) {
        let now = Instant::now();
        let mut last = self.last_pet.lock().unwrap();
        if last.is_some_and(|t| now.duration_since(t) < PET_REPEAT) {
            return;
        }
        *last = Some(now);
        push_capped(
            &pet_log_path(&self.data_dir),
            PetSighting {
                time: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
                kind: kind_name(kind).into(),
            },
            PET_LOG_MAX,
        );
    }

    fn log_sleep(&self, still_minutes: u32, sound: &str) {
        let now = chrono::Local::now();
        let from = now - chrono::Duration::minutes(still_minutes as i64);
        push_capped(
            &sleep_log_path(&self.data_dir),
            SleepEntry {
                date: now.format("%Y-%m-%d").to_string(),
                still_from: from.format("%H:%M").to_string(),
                still_minutes,
                sound: sound.into(),
            },
            SLEEP_LOG_MAX,
        );
    }

    fn store(&self, p: &Presence, mode: DistanceMode) {
        *self.shared.lock().unwrap() = Shared {
            present: p.present,
            kind: p.kind,
            confidence: p.confidence,
            reading: p.reading,
            mode,
        };
    }

    /// Everything the web panel and the diagnostics screen show.
    pub fn snapshot_json(&self) -> Value {
        let s = self.shared.lock().unwrap().clone();
        let tgt = |t: Option<RadarTarget>| {
            t.map(|t| json!({"distance_cm": t.distance_cm, "energy": t.energy}))
        };
        json!({
            "enabled": self.cfg.enabled,
            "online": self.online(),
            "uart": self.uart.load(Ordering::Relaxed),
            "suspended": self.suspended.load(Ordering::Relaxed),
            "present": s.present,
            "target": kind_name(s.kind),
            "confidence": s.confidence,
            "distance_cm": s.reading.nearest_cm(),
            "moving": tgt(s.reading.moving),
            "stationary": tgt(s.reading.stationary),
            "max_distance_cm": self.cfg.max_distance_cm,
            "glance": s.mode == DistanceMode::Glance,
            "touch": s.mode == DistanceMode::Touch,
            "held_notifications": self.bus.held_count(),
            "toggles": self.toggles().0,
            "pet_log": self.pet_log(),
            "sleep_log": self.sleep_log(),
        })
    }

    /// One line for the on-device Diagnostics card.
    pub fn status_text(&self) -> String {
        if !self.online() {
            return "no radar".into();
        }
        let s = self.shared.lock().unwrap().clone();
        if !s.present {
            return "empty".into();
        }
        match s.reading.nearest_cm() {
            Some(d) => format!("{} {} cm", kind_name(s.kind), d),
            None => kind_name(s.kind).to_owned(),
        }
    }

    /// Send the current state to whoever listens (start-up, `Command::UiReady`).
    pub fn emit(&self) {
        let s = self.shared.lock().unwrap().clone();
        self.bus.emit(Event::RadarPresence {
            present: s.present,
            target: s.kind,
            distance_cm: s.reading.nearest_cm().unwrap_or(0),
            moving: s.reading.moving,
            stationary: s.reading.stationary,
            confidence: s.confidence,
        });
        self.bus.emit(Event::DistanceUi {
            glance: s.mode == DistanceMode::Glance,
            touch: s.mode == DistanceMode::Touch,
        });
    }
}

// ------------------------------------------------------------------ hardware

/// Latest samples written by the hardware thread, read by the brain task.
#[derive(Default)]
struct HwState {
    out_high: Option<bool>,
    reading: Option<(Reading, Instant)>,
}

/// A report older than this means the UART is quiet: fall back to the OUT pin.
const UART_STALE: Duration = Duration::from_secs(3);

#[cfg(target_os = "linux")]
fn open_uart(path: &str, baud: u32) -> Option<std::fs::File> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;

    #[repr(C)]
    struct Termios2 {
        c_iflag: u32,
        c_oflag: u32,
        c_cflag: u32,
        c_lflag: u32,
        c_line: u8,
        c_cc: [u8; 19],
        c_ispeed: u32,
        c_ospeed: u32,
    }
    const TCGETS2: u32 = 0x802C_542A;
    const TCSETS2: u32 = 0x402C_542B;
    const CBAUD: u32 = 0o010017;
    const BOTHER: u32 = 0o010000;
    const CS8: u32 = 0o60;
    const CREAD: u32 = 0o200;
    const CLOCAL: u32 = 0o4000;

    if !Path::new(path).exists() {
        return None;
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let fd = file.as_raw_fd();
    // SAFETY: Termios2 is plain data; TCGETS2/TCSETS2 take exactly this struct.
    unsafe {
        let mut t: Termios2 = std::mem::zeroed();
        if libc::ioctl(fd, TCGETS2 as _, &mut t as *mut Termios2) < 0 {
            return None;
        }
        t.c_iflag = 0;
        t.c_oflag = 0;
        t.c_lflag = 0;
        t.c_cflag = (t.c_cflag & !CBAUD) | BOTHER | CS8 | CREAD | CLOCAL;
        t.c_ispeed = baud;
        t.c_ospeed = baud;
        t.c_cc[6] = 0; // VMIN
        t.c_cc[5] = 0; // VTIME
        if libc::ioctl(fd, TCSETS2 as _, &t as *const Termios2) < 0 {
            return None;
        }
    }
    Some(file)
}

#[cfg(not(target_os = "linux"))]
fn open_uart(_: &str, _: u32) -> Option<std::fs::File> {
    None
}

/// Start the radar. Without the GPIO chip and the UART it only registers itself as offline.
pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let svc = st.radar.clone();
    if !svc.cfg.enabled {
        tracing::info!("radar: disabled in config");
        return;
    }
    let out = crate::gpio::inputs(
        &[svc.cfg.out_gpio],
        crate::gpio::Pull::Down,
        crate::gpio::Edge::None,
        "homepot-radar",
    );
    let uart = open_uart(&svc.cfg.uart_device, svc.cfg.uart_baud);
    if out.is_none() && uart.is_none() {
        tracing::info!("radar: no OUT pin and no UART; presence automations are idle");
        return;
    }
    svc.online.store(true, Ordering::Relaxed);
    svc.uart.store(uart.is_some(), Ordering::Relaxed);
    tracing::info!(
        "radar: OUT pin {}, UART {}",
        if out.is_some() { "on" } else { "off" },
        if uart.is_some() {
            "on"
        } else {
            "off (OUT only)"
        }
    );

    let hw = Arc::new(Mutex::new(HwState::default()));
    // Reader thread: blocking reads stay off the async workers.
    {
        let hw = Arc::downgrade(&hw);
        let (max_cm, gates) = (svc.cfg.max_distance_cm, svc.cfg.ignored_gates.clone());
        let _ = std::thread::Builder::new()
            .name("homepot-radar".into())
            .spawn(move || {
                use std::io::Read;
                let mut uart = uart;
                let mut parser = Ld2410Parser::default();
                let mut buf = [0u8; 256];
                while let Some(hw) = hw.upgrade() {
                    let out_high = out.as_ref().and_then(|l| l.get(0).ok());
                    let mut reading = None;
                    if let Some(f) = uart.as_mut() {
                        while let Ok(n) = f.read(&mut buf) {
                            if n == 0 {
                                break;
                            }
                            for frame in parser.feed(&buf[..n]) {
                                reading = Some(filter_frame(&frame, max_cm, &gates));
                            }
                        }
                    }
                    {
                        let mut s = hw.lock().unwrap();
                        s.out_high = out_high;
                        if let Some(r) = reading {
                            s.reading = Some((r, Instant::now()));
                        }
                    }
                    drop(hw);
                    std::thread::sleep(Duration::from_millis(50));
                }
            });
    }

    let mut events = st.bus.subscribe();
    rt.spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        let mut brain = RadarBrain::new(&svc.cfg, svc.toggles(), true);
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        let mut sound_kind = String::new();
        loop {
            tokio::select! {
                _ = tick.tick() => {
                    if svc.suspended.load(Ordering::Relaxed) {
                        continue;
                    }
                    brain.set_toggles(svc.toggles());
                    brain.set_camera_available(st.vision.snapshot().enabled);
                    if let Some(l) = svc.lux.lock().unwrap().take() {
                        crate::voice::tts::set_dark_room(l < DARK_BELOW);
                        brain.on_lux(l);
                    }
                    let now = Instant::now();
                    let mut acts = Vec::new();
                    if let Some((kind, score)) = svc.verify.lock().unwrap().take() {
                        acts.extend(brain.on_verify(kind, score, now));
                    }
                    let input = {
                        let s = hw.lock().unwrap();
                        Input {
                            out_high: s.out_high,
                            reading: s.reading.filter(|(_, t)| now.duration_since(*t) < UART_STALE).map(|(r, _)| r),
                        }
                    };
                    acts.extend(brain.tick(&input, now));
                    svc.store(&brain.presence, brain.distance_mode());
                    apply(&st, &svc, acts, &sound_kind).await;
                }
                ev = events.recv() => match ev {
                    Ok(e) => {
                        if let Event::SleepSound(k) = &e { sound_kind = k.clone(); }
                        let acts = brain.on_event(&e, Instant::now());
                        apply(&st, &svc, acts, &sound_kind).await;
                    }
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
            }
        }
    });
}

/// Carry out what the brain decided.
async fn apply(st: &Arc<ServiceState>, svc: &RadarService, acts: Vec<Act>, sound_kind: &str) {
    for act in acts {
        match act {
            Act::Emit(e) => st.bus.emit(e),
            Act::Cmd(c) => st.bus.send(c),
            Act::CameraSleep(sleep) => {
                if !crate::services::guards::travel_mode() {
                    st.vision.set_gate(sleep);
                }
            }
            Act::RequestVerify => st.vision.request("verify"),
            Act::PetLog(kind) => svc.log_pet(kind),
            Act::SleepLog { still_minutes } => svc.log_sleep(still_minutes, sound_kind),
            Act::HoldNotifications(hold) => {
                let released = st.bus.hold_notifications(hold);
                if released > 0 {
                    tracing::info!("radar: released {released} held notification(s)");
                }
            }
            Act::RingAgain => {
                let _ = st.timers.add_timer(5, "Time to get up");
            }
            Act::VoiceGain(g) => crate::voice::tts::set_voice_gain(g),
            Act::AwayAlert => {
                if st.vision.snapshot().away_mode {
                    st.bus.emit(Event::SoundAlert {
                        kind: "person_detected".into(),
                        confidence: 0.8,
                    });
                }
            }
            Act::StopMeeting => {
                if let Err(e) = crate::services::meetings::toggle(st) {
                    tracing::warn!("radar: could not stop the meeting: {e:#}");
                } else {
                    st.bus
                        .emit(Event::Toast("Meeting stopped: the room is empty".into()));
                }
            }
            Act::StopSleepSound => st.bus.send(Command::SleepSound {
                kind: String::new(),
                minutes: 0,
            }),
            Act::Greeting if st.bus.dnd() => {}
            Act::Greeting => st.bus.send(Command::Speak("Welcome back.".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A valid LD2410C basic report.
    fn frame_bytes(state: u8, mdist: u16, men: u8, sdist: u16, sen: u8) -> Vec<u8> {
        let mut data = vec![0x02, 0xAA, state];
        data.extend(mdist.to_le_bytes());
        data.push(men);
        data.extend(sdist.to_le_bytes());
        data.push(sen);
        data.extend(0u16.to_le_bytes());
        data.extend([0x55, 0x00]);
        let mut f = HEADER.to_vec();
        f.extend((data.len() as u16).to_le_bytes());
        f.extend(data);
        f.extend(FOOTER);
        f
    }

    #[test]
    fn parses_a_valid_frame() {
        let mut p = Ld2410Parser::default();
        let frames = p.feed(&frame_bytes(3, 120, 60, 95, 40));
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].state, 3);
        assert_eq!(
            frames[0].moving,
            RadarTarget {
                distance_cm: 120,
                energy: 60
            }
        );
        assert_eq!(
            frames[0].stationary,
            RadarTarget {
                distance_cm: 95,
                energy: 40
            }
        );
    }

    #[test]
    fn parses_frames_split_over_reads_and_back_to_back() {
        let bytes = frame_bytes(1, 200, 80, 0, 0);
        let mut p = Ld2410Parser::default();
        let mut got = Vec::new();
        for chunk in bytes.chunks(3) {
            got.extend(p.feed(chunk));
        }
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].moving.distance_cm, 200);
        // Two frames in one read.
        let mut two = frame_bytes(2, 0, 0, 150, 30);
        two.extend(frame_bytes(0, 0, 0, 0, 0));
        assert_eq!(Ld2410Parser::default().feed(&two).len(), 2);
    }

    #[test]
    fn resyncs_after_garbage() {
        let mut p = Ld2410Parser::default();
        let mut noise = vec![
            0x00, 0xF4, 0xF3, 0x12, 0xFF, 0xF4, 0xF3, 0xF2, 0xF1, 0xFF, 0xFF,
        ]; // a fake header with a huge length
        noise.extend(frame_bytes(2, 0, 0, 80, 50));
        let frames = p.feed(&noise);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].stationary.distance_cm, 80);
        // A frame with a bad footer is skipped, the next good one still parses.
        let mut bad = frame_bytes(1, 100, 10, 0, 0);
        let n = bad.len();
        bad[n - 1] = 0x00;
        bad.extend(frame_bytes(1, 130, 10, 0, 0));
        let frames = Ld2410Parser::default().feed(&bad);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].moving.distance_cm, 130);
        // Non-report data types are ignored.
        let mut other = frame_bytes(1, 100, 10, 0, 0);
        other[6] = 0x01;
        assert!(Ld2410Parser::default().feed(&other).is_empty());
        // Pure noise leaves nothing behind that could grow forever.
        let mut p = Ld2410Parser::default();
        for _ in 0..100 {
            assert!(p.feed(&[0x11; 50]).is_empty());
        }
        assert!(p.buf.len() <= 3);
    }

    #[test]
    fn far_targets_and_ignored_gates_are_dropped() {
        let f = |state, md, sd| Frame {
            state,
            moving: RadarTarget {
                distance_cm: md,
                energy: 50,
            },
            stationary: RadarTarget {
                distance_cm: sd,
                energy: 50,
            },
        };
        // Inside the range, nothing ignored.
        let r = filter_frame(&f(3, 100, 200), 300, &[]);
        assert!(r.moving.is_some() && r.stationary.is_some());
        assert_eq!(r.nearest_cm(), Some(100));
        // Beyond max distance: dropped.
        let r = filter_frame(&f(3, 100, 301), 300, &[]);
        assert!(r.moving.is_some() && r.stationary.is_none());
        assert!(!filter_frame(&f(1, 450, 0), 300, &[]).present());
        // Gate = distance / 75: 100 cm is gate 1, 200 cm is gate 2.
        assert_eq!(gate_of(100), 1);
        assert_eq!(gate_of(74), 0);
        let r = filter_frame(&f(3, 100, 200), 300, &[1]);
        assert!(r.moving.is_none() && r.stationary.is_some());
        assert!(!filter_frame(&f(3, 100, 200), 300, &[1, 2]).present());
        // The state byte decides what exists.
        assert!(!filter_frame(&f(0, 100, 100), 300, &[]).present());
        let r = filter_frame(&f(2, 100, 100), 300, &[]);
        assert!(r.moving.is_none() && r.stationary.is_some());
    }

    #[test]
    fn presence_needs_1_2_s_high_and_away_needs_the_hold_time() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut d = PresenceDebouncer::new(45);
        // A 1 s blip is not presence.
        assert_eq!(d.update(true, at(0)), None);
        assert_eq!(d.update(true, at(1000)), None);
        assert_eq!(d.update(false, at(1100)), None);
        // 1.2 s high is.
        assert_eq!(d.update(true, at(2000)), None);
        assert_eq!(d.update(true, at(3100)), None);
        assert_eq!(d.update(true, at(3200)), Some(true));
        assert_eq!(d.update(true, at(4000)), None);
        // Short dropouts do not end it, and the countdown restarts after each.
        assert_eq!(d.update(false, at(5000)), None);
        assert_eq!(d.update(false, at(40_000)), None);
        assert_eq!(d.update(true, at(41_000)), None);
        assert_eq!(d.update(false, at(42_000)), None);
        assert_eq!(d.empty_for(at(50_000)), Duration::from_secs(8));
        assert_eq!(d.update(false, at(86_999)), None);
        assert_eq!(d.update(false, at(87_000)), Some(false));
        assert_eq!(d.update(false, at(90_000)), None);
    }

    #[test]
    fn routing_for_all_five_kinds() {
        let p = route(TargetKind::Person);
        assert!(
            p.wake
                && p.face_gestures
                && p.greeting
                && p.follow_me_resume
                && p.release_notifications
                && p.desk_timer
                && p.away_alert
        );
        assert!(!p.pet_log && !p.night_clock && !p.camera_sleep);
        for pet in [TargetKind::Dog, TargetKind::Cat] {
            let r = route(pet);
            assert!(r.pet_log && r.camera_sleep);
            assert!(
                !r.wake
                    && !r.follow_me_resume
                    && !r.desk_timer
                    && !r.away_alert
                    && !r.greeting
                    && !r.face_gestures
            );
        }
        let o = route(TargetKind::Other);
        assert_eq!(
            o,
            Routing {
                camera_sleep: true,
                ..Default::default()
            }
        );
        let d = route(TargetKind::UnknownDark);
        assert!(d.night_clock && d.bedside_sleep && !d.away_alert && !d.wake && !d.greeting);
        assert_eq!(
            route(TargetKind::Empty),
            Routing {
                camera_sleep: true,
                ..Default::default()
            }
        );
        assert_eq!(parse_kind("dog"), Some(TargetKind::Dog));
        assert_eq!(parse_kind("unknown_dark"), Some(TargetKind::UnknownDark));
        assert_eq!(parse_kind("banana"), None);
        assert_eq!(kind_name(TargetKind::Cat), "cat");
    }

    #[test]
    fn camera_gate_and_distance_ui() {
        assert!(camera_should_sleep(true, false, None));
        assert!(!camera_should_sleep(true, true, Some(TargetKind::Person)));
        assert!(camera_should_sleep(true, true, Some(TargetKind::Dog)));
        assert!(camera_should_sleep(true, true, Some(TargetKind::Other)));
        assert!(
            !camera_should_sleep(false, false, None),
            "switched off: never held asleep"
        );
        assert!(!camera_should_sleep(true, true, None), "kind not known yet");

        use DistanceMode::*;
        assert_eq!(distance_mode(Normal, Some(151)), Glance);
        assert_eq!(distance_mode(Normal, Some(150)), Normal);
        assert_eq!(distance_mode(Normal, Some(59)), Touch);
        assert_eq!(distance_mode(Normal, Some(60)), Normal);
        // Hysteresis: it takes 10 cm more to leave a mode.
        assert_eq!(distance_mode(Glance, Some(145)), Glance);
        assert_eq!(distance_mode(Glance, Some(139)), Normal);
        assert_eq!(distance_mode(Touch, Some(65)), Touch);
        assert_eq!(distance_mode(Touch, Some(70)), Normal);
        assert_eq!(distance_mode(Glance, None), Normal);
    }

    #[test]
    fn notifications_wait_until_someone_is_near() {
        assert!(should_hold_notifications(true, true, false, None));
        assert!(should_hold_notifications(true, true, true, Some(200)));
        assert!(!should_hold_notifications(true, true, true, Some(149)));
        assert!(
            !should_hold_notifications(false, true, false, None),
            "switched off"
        );
        assert!(
            !should_hold_notifications(true, false, false, None),
            "no radar: never hold"
        );
    }

    #[test]
    fn follow_me_pauses_and_resumes_what_it_paused() {
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        let mut f = FollowMe::default();
        assert_eq!(f.step(true, TargetKind::Person, true, s(0)), None);
        assert_eq!(
            f.step(false, TargetKind::Empty, true, s(60)),
            Some(FollowAction::Pause)
        );
        assert_eq!(f.step(false, TargetKind::Empty, false, s(61)), None);
        // A dog walking in does not bring the music back.
        assert_eq!(f.step(true, TargetKind::Dog, false, s(100)), None);
        assert_eq!(
            f.step(true, TargetKind::Person, false, s(200)),
            Some(FollowAction::Resume)
        );
        assert_eq!(f.step(true, TargetKind::Person, true, s(201)), None);
        // Music the user paused is left alone.
        let mut f = FollowMe::default();
        assert_eq!(f.step(false, TargetKind::Empty, false, s(0)), None);
        assert_eq!(f.step(true, TargetKind::Person, false, s(10)), None);
        // Too long away: stay paused.
        let mut f = FollowMe::default();
        assert_eq!(
            f.step(false, TargetKind::Empty, true, s(0)),
            Some(FollowAction::Pause)
        );
        assert_eq!(f.step(true, TargetKind::Person, false, s(3 * 3600)), None);
    }

    #[test]
    fn meeting_stops_after_three_empty_minutes() {
        assert!(!meeting_should_stop(true, true, Duration::from_secs(179)));
        assert!(meeting_should_stop(true, true, Duration::from_secs(180)));
        assert!(!meeting_should_stop(false, true, Duration::from_secs(500)));
        assert!(!meeting_should_stop(true, false, Duration::from_secs(500)));
    }

    #[test]
    fn stillness_for_25_minutes_means_asleep() {
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        let mut t = StillnessTracker::default();
        assert!(!t.update(true, false, s(0)));
        assert!(!t.update(true, false, s(24 * 60)));
        assert!(t.update(true, false, s(25 * 60)));
        assert!(!t.update(true, false, s(26 * 60)), "once");
        // A short turn-over does not reset it; real movement does.
        let mut t = StillnessTracker::default();
        t.update(true, false, s(0));
        t.update(true, true, s(600));
        t.update(true, false, s(610));
        assert!(t.update(true, false, s(25 * 60)));
        let mut t = StillnessTracker::default();
        t.update(true, false, s(0));
        for i in 0..4 {
            t.update(true, true, s(600 + i * 10));
        }
        assert!(
            !t.update(true, false, s(25 * 60)),
            "walking about resets the clock"
        );
        assert!(t.update(true, false, s(630 + 25 * 60)));
        // Leaving resets everything.
        let mut t = StillnessTracker::default();
        t.update(true, false, s(0));
        t.update(false, false, s(100));
        assert!(!t.update(true, false, s(25 * 60)));
    }

    #[test]
    fn bed_check_rings_again_once() {
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        assert!(!bed_check_due(None, s(1000), true, false));
        assert!(!bed_check_due(Some(s(0)), s(239), true, false));
        assert!(bed_check_due(Some(s(0)), s(240), true, false));
        assert!(
            !bed_check_due(Some(s(0)), s(300), false, false),
            "already up"
        );
        assert!(
            !bed_check_due(Some(s(0)), s(300), true, true),
            "rung already"
        );
    }

    #[test]
    fn break_nudge_after_an_hour_at_the_desk() {
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        let mut n = BreakNudger::default();
        for m in 0..60 {
            assert!(!n.update(true, s(m * 60)));
        }
        assert!(n.update(true, s(3600)));
        assert!(!n.update(true, s(3600 + 59 * 60)), "next one an hour later");
        assert!(n.update(true, s(7200)));
        // A short walk does not reset; a long absence does.
        let mut n = BreakNudger::default();
        n.update(true, s(0));
        n.update(false, s(100));
        n.update(true, s(200));
        assert!(n.update(true, s(3600)));
        let mut n = BreakNudger::default();
        n.update(true, s(0));
        n.update(false, s(400));
        assert!(!n.update(true, s(3600)));
    }

    #[test]
    fn dark_wake_and_adaptive_gain() {
        assert_eq!(
            dark_wake_action(true, true, Some(0.02)),
            DarkAction::WakeDim
        );
        assert_eq!(dark_wake_action(true, true, Some(0.5)), DarkAction::None);
        assert_eq!(dark_wake_action(true, true, None), DarkAction::None);
        assert_eq!(dark_wake_action(false, true, Some(0.0)), DarkAction::None);
        assert_eq!(dark_wake_action(true, false, Some(0.0)), DarkAction::None);
        assert!((adaptive_gain(Some(30)) - 0.7).abs() < 1e-5);
        assert!((adaptive_gain(Some(300)) - 1.6).abs() < 1e-5);
        assert!(adaptive_gain(Some(150)) > adaptive_gain(Some(100)));
        assert_eq!(adaptive_gain(None), 1.0);
    }

    #[test]
    fn desk_sleep_decision_is_pure() {
        let s = Duration::from_secs;
        assert!(desk_sleep_due(true, false, s(120), false));
        assert!(!desk_sleep_due(true, false, s(119), false), "not yet");
        assert!(!desk_sleep_due(false, false, s(600), false), "toggle off");
        assert!(
            !desk_sleep_due(true, true, s(600), false),
            "someone is there"
        );
        assert!(
            !desk_sleep_due(true, false, s(600), true),
            "only once per absence"
        );
        assert!(
            TOGGLE_KEYS.contains(&"desk_sleep")
                && Toggles::from_config(&RadarConfig::default()).get("desk_sleep")
        );
    }

    #[test]
    fn the_screen_sleeps_once_when_the_desk_stays_empty_and_rearms_when_someone_returns() {
        let t0 = Instant::now();
        let s = |ms: u64| t0 + Duration::from_millis(ms);
        let sleeps = |acts: &[Act]| {
            acts.iter()
                .filter(|a| **a == Act::Emit(Event::ScreenSleep))
                .count()
        };
        let mut b = brain(false);
        b.tick(&present_input(120, true), s(0));
        b.tick(&present_input(120, true), s(1300));
        assert!(b.presence.present);
        let gone = Input {
            out_high: Some(false),
            reading: None,
        };
        let mut total = 0;
        let mut ms = 2_000;
        while ms < 60_000 {
            total += sleeps(&b.tick(&gone, s(ms)));
            ms += 1_000;
        }
        assert_eq!(total, 0, "not before two minutes of an empty desk");
        while ms < 400_000 {
            total += sleeps(&b.tick(&gone, s(ms)));
            ms += 1_000;
        }
        assert_eq!(total, 1, "exactly once");
        // Back and gone again: it can fire again.
        b.tick(&present_input(120, true), s(401_000));
        b.tick(&present_input(120, true), s(402_500));
        assert!(b.presence.present);
        let mut again = 0;
        let mut ms = 403_000;
        while ms < 800_000 {
            again += sleeps(&b.tick(&gone, s(ms)));
            ms += 1_000;
        }
        assert_eq!(again, 1);
        // With the toggle off nothing is sent.
        let cfg = RadarConfig {
            desk_sleep: false,
            verify_with_camera: false,
            ..Default::default()
        };
        let mut off = RadarBrain::new(&cfg, Toggles::from_config(&cfg), true);
        off.tick(&present_input(120, true), s(0));
        off.tick(&present_input(120, true), s(1300));
        let mut n = 0;
        for k in 2..400 {
            n += sleeps(&off.tick(&gone, s(k * 1000)));
        }
        assert_eq!(n, 0);
    }

    fn brain(verify: bool) -> RadarBrain {
        let cfg = RadarConfig {
            verify_with_camera: verify,
            ..Default::default()
        };
        RadarBrain::new(&cfg, Toggles::from_config(&cfg), true)
    }

    fn present_input(dist: u16, moving: bool) -> Input {
        let t = RadarTarget {
            distance_cm: dist,
            energy: 50,
        };
        Input {
            out_high: Some(true),
            reading: Some(Reading {
                moving: moving.then_some(t),
                stationary: (!moving).then_some(t),
            }),
        }
    }

    fn has(acts: &[Act], f: impl Fn(&Act) -> bool) -> bool {
        acts.iter().any(f)
    }

    #[test]
    fn a_person_arrives_with_camera_verification() {
        let t0 = Instant::now();
        let s = |ms: u64| t0 + Duration::from_millis(ms);
        let mut b = brain(true);
        assert!(b
            .tick(&present_input(120, true), s(0))
            .iter()
            .all(|a| matches!(a, Act::HoldNotifications(_))));
        let acts = b.tick(&present_input(120, true), s(1300));
        assert!(has(&acts, |a| *a == Act::RequestVerify));
        assert!(has(&acts, |a| *a == Act::CameraSleep(false)));
        assert!(
            !has(&acts, |a| matches!(
                a,
                Act::Emit(Event::RadarPresence { .. })
            )),
            "no verdict before the camera answers"
        );
        // The answer: a person.
        let acts = b.on_verify(TargetKind::Person, 0.9, s(2000));
        assert!(has(&acts, |a| matches!(
            a,
            Act::Emit(Event::RadarPresence {
                present: true,
                target: TargetKind::Person,
                ..
            })
        )));
        assert!(has(&acts, |a| *a == Act::Emit(Event::WakeScreen)));
        assert!(has(&acts, |a| *a == Act::Greeting));
        assert!(has(&acts, |a| *a == Act::AwayAlert));
        assert!(!has(&acts, |a| matches!(a, Act::PetLog(_))));
        // Someone within 150 cm releases held notifications.
        let acts = b.tick(&present_input(120, true), s(2500));
        assert!(has(&acts, |a| *a == Act::HoldNotifications(false)));
    }

    #[test]
    fn a_dog_wakes_nothing_and_is_logged() {
        let t0 = Instant::now();
        let s = |ms: u64| t0 + Duration::from_millis(ms);
        let mut b = brain(true);
        b.tick(&present_input(100, true), s(0));
        b.tick(&present_input(100, true), s(1300));
        let acts = b.on_verify(TargetKind::Dog, 0.8, s(1500));
        assert!(has(&acts, |a| *a == Act::PetLog(TargetKind::Dog)));
        assert!(
            has(&acts, |a| *a == Act::CameraSleep(true)),
            "camera back to sleep"
        );
        for bad in [Act::Emit(Event::WakeScreen), Act::Greeting, Act::AwayAlert] {
            assert!(!has(&acts, |a| *a == bad), "{bad:?}");
        }
        // No music change and no desk timer for a pet.
        let mut b = brain(false);
        b.playing = true;
        b.tick(&present_input(100, true), s(0));
        let a = b.tick(&present_input(100, true), s(1300));
        assert!(
            has(&a, |x| *x == Act::Greeting),
            "radar only: assumed person"
        );
    }

    #[test]
    fn an_unknown_dark_target_gets_a_dim_clock_and_never_an_alarm() {
        let t0 = Instant::now();
        let s = |ms: u64| t0 + Duration::from_millis(ms);
        let mut b = brain(true);
        b.tick(&present_input(100, false), s(0));
        b.tick(&present_input(100, false), s(1300));
        let acts = b.on_verify(TargetKind::UnknownDark, 0.5, s(1500));
        assert!(has(&acts, |a| matches!(
            a,
            Act::Cmd(Command::SetBrightness(_))
        )));
        assert!(has(&acts, |a| *a == Act::Emit(Event::WakeScreen)));
        assert!(!has(&acts, |a| *a == Act::AwayAlert || *a == Act::Greeting));
    }

    #[test]
    fn the_camera_not_answering_falls_back_to_person() {
        let t0 = Instant::now();
        let s = |ms: u64| t0 + Duration::from_millis(ms);
        let mut b = brain(true);
        b.tick(&present_input(100, true), s(0));
        b.tick(&present_input(100, true), s(1300));
        assert!(!has(
            &b.tick(&present_input(100, true), s(5000)),
            |a| matches!(a, Act::Emit(Event::RadarPresence { .. }))
        ));
        let acts = b.tick(&present_input(100, true), s(10_000));
        assert!(has(&acts, |a| matches!(
            a,
            Act::Emit(Event::RadarPresence {
                target: TargetKind::Person,
                ..
            })
        )));
    }

    #[test]
    fn leaving_pauses_music_gates_the_camera_and_stops_a_meeting() {
        let t0 = Instant::now();
        let s = |ms: u64| t0 + Duration::from_millis(ms);
        let mut b = brain(false);
        b.tick(&present_input(100, true), s(0));
        b.tick(&present_input(100, true), s(1300));
        b.on_event(&Event::Playing(true), s(1400));
        b.on_event(
            &Event::MeetingState {
                recording: true,
                summarizing: false,
                elapsed_s: 5,
            },
            s(1400),
        );
        let empty = Input {
            out_high: Some(false),
            reading: None,
        };
        b.tick(&empty, s(2000));
        // 45 s later: away -> camera sleeps and the music pauses.
        let acts = b.tick(&empty, s(47_000));
        assert!(has(&acts, |a| matches!(
            a,
            Act::Emit(Event::RadarPresence { present: false, .. })
        )));
        assert!(has(&acts, |a| *a == Act::CameraSleep(true)));
        assert!(has(&acts, |a| *a == Act::Cmd(Command::MusicTogglePlay)));
        assert!(!has(&acts, |a| *a == Act::StopMeeting));
        // 180 s of empty room: the meeting stops (once).
        let acts = b.tick(&empty, s(2000 + 180_000));
        assert!(has(&acts, |a| *a == Act::StopMeeting));
        assert!(!has(&b.tick(&empty, s(2000 + 181_000)), |a| *a
            == Act::StopMeeting));
    }

    #[test]
    fn stillness_in_the_dark_logs_sleep_and_stops_the_sound() {
        let t0 = Instant::now();
        let s = |ms: u64| t0 + Duration::from_millis(ms);
        let mut b = brain(false);
        b.on_event(&Event::SleepSound("rain".into()), s(0));
        b.tick(&present_input(150, false), s(0));
        b.tick(&present_input(150, false), s(1300));
        let mut fired = Vec::new();
        for m in 1..=26u64 {
            fired.extend(b.tick(&present_input(150, false), s(1300 + m * 60_000)));
        }
        assert_eq!(
            fired
                .iter()
                .filter(|a| matches!(a, Act::SleepLog { still_minutes: 25 }))
                .count(),
            1
        );
        assert!(has(&fired, |a| *a == Act::StopSleepSound));
    }

    #[test]
    fn dismissed_alarm_with_a_person_still_in_bed_rings_again() {
        let t0 = Instant::now();
        let s = |ms: u64| t0 + Duration::from_millis(ms);
        let mut b = brain(false);
        b.tick(&present_input(150, false), s(0));
        b.tick(&present_input(150, false), s(1300));
        b.on_event(
            &Event::Ringing(Some(Ringing::Alarm {
                id: 1,
                label: String::new(),
                music: false,
            })),
            s(2000),
        );
        b.on_event(&Event::Ringing(None), s(10_000));
        assert!(!has(
            &b.tick(&present_input(150, false), s(100_000)),
            |a| *a == Act::RingAgain
        ));
        assert!(has(
            &b.tick(&present_input(150, false), s(10_000 + 240_000)),
            |a| *a == Act::RingAgain
        ));
        assert!(!has(
            &b.tick(&present_input(150, false), s(10_000 + 260_000)),
            |a| *a == Act::RingAgain
        ));
    }

    #[test]
    fn distance_ui_follows_the_target_and_the_switch() {
        let t0 = Instant::now();
        let s = |ms: u64| t0 + Duration::from_millis(ms);
        let mut b = brain(false);
        b.tick(&present_input(200, true), s(0));
        let acts = b.tick(&present_input(200, true), s(1300));
        assert!(has(&acts, |a| *a
            == Act::Emit(Event::DistanceUi {
                glance: true,
                touch: false
            })));
        let acts = b.tick(&present_input(40, true), s(1600));
        assert!(has(&acts, |a| *a
            == Act::Emit(Event::DistanceUi {
                glance: false,
                touch: true
            })));
        let mut t = b.toggles.clone();
        t.set("distance_ui", false);
        b.set_toggles(t);
        assert!(has(&b.tick(&present_input(40, true), s(1900)), |a| *a
            == Act::Emit(Event::DistanceUi {
                glance: false,
                touch: false
            })));
    }

    #[test]
    fn toggles_and_logs_are_saved() {
        let dir = std::env::temp_dir().join(format!("homepot-radar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let svc = RadarService::new_in(crate::bus::Bus::new(), &Config::default(), &dir);
        assert!(!svc.toggles().get("adaptive_volume"), "off by default");
        assert!(svc.toggles().get("camera_gate"));
        svc.set_toggle("adaptive_volume", true).unwrap();
        svc.set_toggle("pet_log", false).unwrap();
        assert!(svc.set_toggle("nonsense", true).is_err());
        let again = RadarService::new_in(crate::bus::Bus::new(), &Config::default(), &dir);
        assert!(again.toggles().get("adaptive_volume") && !again.toggles().get("pet_log"));
        // Pet log: newest first, capped at 50, repeats within 5 minutes are not logged twice.
        again.log_pet(TargetKind::Cat);
        again.log_pet(TargetKind::Cat);
        assert_eq!(again.pet_log().len(), 1);
        assert_eq!(again.pet_log()[0].kind, "cat");
        for i in 0..60 {
            push_capped(
                &pet_log_path(&dir),
                PetSighting {
                    time: format!("t{i}"),
                    kind: "dog".into(),
                },
                PET_LOG_MAX,
            );
        }
        assert_eq!(again.pet_log().len(), PET_LOG_MAX);
        assert_eq!(again.pet_log()[0].time, "t59");
        // Sleep log is JSON in the state folder and feeds the briefing.
        again.log_sleep(25, "rain");
        assert!(sleep_log_path(&dir).is_file());
        let today = chrono::Local::now().date_naive();
        assert!(last_sleep_sentence(&dir, today).is_some());
        assert!(last_sleep_sentence(&dir, today + chrono::Duration::days(5)).is_none());
        // The snapshot has the fields the panel draws.
        let j = again.snapshot_json();
        assert_eq!(j["online"], false);
        assert_eq!(j["target"], "empty");
        assert_eq!(j["toggles"]["adaptive_volume"], true);
        assert_eq!(again.status_text(), "no radar");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn held_notifications_wait_on_the_bus_and_come_out_in_order() {
        let bus = crate::bus::Bus::new();
        let mut rx = bus.subscribe();
        assert_eq!(bus.hold_notifications(true), 0);
        bus.emit(Event::HealthNudge("stretch".into()));
        bus.emit(Event::Toast("not held".into()));
        bus.emit(Event::HealthNudge("again".into()));
        assert_eq!(bus.held_count(), 2);
        assert_eq!(rx.try_recv().unwrap(), Event::Toast("not held".into()));
        assert!(rx.try_recv().is_err());
        assert_eq!(bus.hold_notifications(false), 2);
        assert_eq!(rx.try_recv().unwrap(), Event::HealthNudge("stretch".into()));
        assert_eq!(rx.try_recv().unwrap(), Event::HealthNudge("again".into()));
    }

    #[test]
    fn config_defaults_match_the_spec() {
        let c = RadarConfig::default();
        assert_eq!(
            (c.out_gpio, c.uart_baud, c.max_distance_cm, c.hold_away_secs),
            (16, 256_000, 300, 45)
        );
        assert_eq!(c.uart_device, "/dev/ttyAMA0");
        assert!(c.verify_with_camera && c.enabled && !c.adaptive_volume);
        assert!(c.ignored_gates.is_empty());
    }
}
