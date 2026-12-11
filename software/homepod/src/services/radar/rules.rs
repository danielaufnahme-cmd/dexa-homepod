//! Pure presence rules: debouncing, target routing and the presence automations (distance mode, follow-me, stillness, breaks).

use super::*;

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
pub(super) const DISTANCE_HYSTERESIS_CM: u32 = 10;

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
pub(super) const FOLLOW_ME_RESUME_WITHIN: Duration = Duration::from_secs(30 * 60);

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
pub(super) const MOVEMENT_RESETS_AFTER: Duration = Duration::from_secs(20);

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

pub const BREAK_AFTER: Duration = Duration::from_secs(60 * 60);
pub(super) const BREAK_RESET_AFTER_AWAY: Duration = Duration::from_secs(5 * 60);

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
