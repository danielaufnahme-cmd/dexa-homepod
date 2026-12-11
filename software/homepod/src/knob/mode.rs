//! What turning the knob does (knob modes), the quick-timer state and the "time edit" lock.

use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KnobMode {
    #[default]
    Volume,
    Scroll,
    /// Quick timer: turn to set the minutes, click to start (another timer can already run).
    Timer,
    /// Timer Dial: turn to add or take minutes off the timer that is already running.
    TimerDial,
}

impl KnobMode {
    pub fn next(self) -> Self {
        match self {
            Self::Volume => Self::Scroll,
            Self::Scroll => Self::Timer,
            Self::Timer => Self::TimerDial,
            Self::TimerDial => Self::Volume,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Volume => "Volume",
            Self::Scroll => "Scroll",
            Self::Timer => "Timer",
            Self::TimerDial => "Timer Dial",
        }
    }
}

/// What the knob needs to know about the rest of the device.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KnobCtx {
    pub mode: KnobMode,
    /// 0..=100
    pub volume_pct: f32,
    pub timer_active: bool,
    pub ringing: bool,
    pub meeting_recording: bool,
    /// Minutes set so far in Timer mode (0 = nothing set, or the draft went stale).
    pub quick_min: u32,
    /// The alarm time editor is open on the screen: turns and the click belong to it.
    pub time_edit: bool,
}

/// Longest quick timer the knob sets.
pub const QUICK_TIMER_MAX_MIN: u32 = 180;
/// A quick-timer draft that was not started within this time is forgotten (the HUD is long gone).
pub const QUICK_TIMER_TTL: Duration = Duration::from_secs(10);

/// The minutes dialled in Timer mode, forgotten after [`QUICK_TIMER_TTL`] without a turn.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct QuickTimer {
    minutes: u32,
    last: Option<Instant>,
}

impl QuickTimer {
    /// The draft at `now` (0 when none or stale).
    pub fn current(&self, now: Instant) -> u32 {
        match self.last {
            Some(t) if now.duration_since(t) <= QUICK_TIMER_TTL => self.minutes,
            _ => 0,
        }
    }

    pub fn set(&mut self, minutes: u32, now: Instant) {
        self.minutes = minutes;
        self.last = Some(now);
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// While the alarm time editor is open the UI sets this; the knob then turns its minutes and the click saves.
static TIME_EDIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_time_edit(on: bool) {
    TIME_EDIT.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn time_edit() -> bool {
    TIME_EDIT.load(std::sync::atomic::Ordering::Relaxed)
}
