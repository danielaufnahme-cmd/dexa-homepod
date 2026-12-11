//! `RadarBrain`: turns radar readings into actions (wake, greet, nudge, sleep logging).

use super::*;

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

pub(super) const VERIFY_TIMEOUT: Duration = Duration::from_secs(8);
pub(super) const EMIT_EVERY: Duration = Duration::from_secs(2);
pub(super) const GREETING_EVERY: Duration = Duration::from_secs(2 * 3600);
pub(super) const ALARM_DARK_BRIGHTNESS: f32 = 0.1;

pub struct RadarBrain {
    pub(super) toggles: Toggles,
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
    pub(super) playing: bool,
    meeting_recording: bool,
    sleep_sound: bool,
    camera_sleep: Option<bool>,
    holding: Option<bool>,
    greeted_at: Option<Instant>,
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
    pub fn on_event(&mut self, ev: &Event, _now: Instant) -> Vec<Act> {
        let mut acts = Vec::new();
        match ev {
            Event::Playing(p) => self.playing = *p,
            Event::MeetingState { recording, .. } => self.meeting_recording = *recording,
            Event::SleepSound(kind) => self.sleep_sound = !kind.is_empty(),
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
