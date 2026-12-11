//! Switch presses: debouncing, single/double/long detection and what each press does.

use std::time::{Duration, Instant};

use super::mode::{KnobCtx, KnobMode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnobPress {
    Short,
    Double,
    Long,
}

const SWITCH_DEBOUNCE: Duration = Duration::from_millis(25);
pub const DOUBLE_WINDOW: Duration = Duration::from_millis(400);

/// Short / double / long press detector for the knob switch. Time is passed in.
/// A short press is only reported once the double-press window has passed, unless double press is
/// switched off (while a meeting records the bookmark must answer at once).
#[derive(Debug, Clone)]
pub struct PressTracker {
    long_press: Duration,
    double_enabled: bool,
    stable: bool,
    raw: bool,
    raw_since: Option<Instant>,
    pressed_at: Option<Instant>,
    long_fired: bool,
    /// Release time of a first short press that may still become a double press.
    waiting_since: Option<Instant>,
    second: bool,
}

impl PressTracker {
    pub fn new(long_press_ms: u64) -> Self {
        Self {
            long_press: Duration::from_millis(long_press_ms),
            double_enabled: true,
            stable: false,
            raw: false,
            raw_since: None,
            pressed_at: None,
            long_fired: false,
            waiting_since: None,
            second: false,
        }
    }

    pub fn set_double_enabled(&mut self, on: bool) {
        self.double_enabled = on;
    }

    /// Feed the switch (`pressed` = held down) at `now`; call often (every few ms).
    pub fn update(&mut self, pressed: bool, now: Instant) -> Option<KnobPress> {
        if pressed != self.raw {
            self.raw = pressed;
            self.raw_since = Some(now);
        }
        if let Some(since) = self.raw_since {
            if now.duration_since(since) >= SWITCH_DEBOUNCE {
                self.raw_since = None;
                if self.raw != self.stable {
                    self.stable = self.raw;
                    if self.stable {
                        self.pressed_at = Some(now);
                        self.long_fired = false;
                        self.second = self
                            .waiting_since
                            .take()
                            .is_some_and(|t| now.duration_since(t) <= DOUBLE_WINDOW);
                    } else {
                        self.pressed_at = None;
                        if self.long_fired {
                            return None;
                        }
                        if self.second {
                            self.second = false;
                            return Some(KnobPress::Double);
                        }
                        if !self.double_enabled {
                            return Some(KnobPress::Short);
                        }
                        self.waiting_since = Some(now);
                    }
                }
            }
        }
        if self.stable && !self.long_fired {
            if let Some(t0) = self.pressed_at {
                if now.duration_since(t0) >= self.long_press {
                    self.long_fired = true;
                    self.second = false;
                    return Some(KnobPress::Long);
                }
            }
        }
        if !self.stable {
            if let Some(t) = self.waiting_since {
                if now.duration_since(t) > DOUBLE_WINDOW {
                    self.waiting_since = None;
                    return Some(KnobPress::Short);
                }
            }
        }
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnobAction {
    /// "★ Important Moment" bookmark in the running meeting.
    Bookmark,
    DismissRinging,
    /// Timer mode: start the dialled minutes as a new timer.
    StartTimer(u32),
    /// Save the time in the open alarm time editor.
    TimeEditOk,
    TogglePlay,
    NextTrack,
    ToggleMute,
}

/// What a press of the switch means right now.
pub fn resolve_press(press: KnobPress, ctx: &KnobCtx) -> KnobAction {
    match press {
        KnobPress::Short | KnobPress::Double if ctx.meeting_recording => KnobAction::Bookmark,
        KnobPress::Short if ctx.ringing => KnobAction::DismissRinging,
        KnobPress::Short if ctx.time_edit => KnobAction::TimeEditOk,
        KnobPress::Short if ctx.mode == KnobMode::Timer && ctx.quick_min > 0 => {
            KnobAction::StartTimer(ctx.quick_min)
        }
        KnobPress::Short => KnobAction::TogglePlay,
        KnobPress::Double if ctx.ringing => KnobAction::DismissRinging,
        KnobPress::Double => KnobAction::NextTrack,
        KnobPress::Long => KnobAction::ToggleMute,
    }
}
