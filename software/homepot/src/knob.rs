//! Rotary knob with a push switch (KY-040 style): CLK / DT quadrature pins and a SW button.
//!
//! The AUX_MODE button cycles what turning the knob does ([`KnobMode`]); a short HUD pill on the
//! screen says which mode is on. All the decisions are pure functions or small state machines that are
//! tested without hardware ([`QuadratureDecoder`], [`PressTracker`], [`resolve_press`], [`rotate`]).
//! The hardware thread only feeds them GPIO edges and levels. No GPIO chip = no knob, quietly.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::bus::{Bus, Button, Command, Event, Press};
use crate::config::Config;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct KnobConfig {
    pub enabled: bool,
    pub clk_gpio: u32,
    pub dt_gpio: u32,
    pub sw_gpio: u32,
    /// Volume change per detent, in percent.
    pub step_pct: u32,
    /// Swap the turning direction.
    pub invert: bool,
    pub long_press_ms: u64,
}

impl Default for KnobConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            clk_gpio: 23,
            dt_gpio: 24,
            sw_gpio: 25,
            step_pct: 4,
            invert: false,
            long_press_ms: 700,
        }
    }
}

// ------------------------------------------------------------------ quadrature decoder

/// Full-step quadrature decoder (one step per detent). Both pins idle high (pull-ups).
/// Bounces and impossible jumps never produce a step: the state machine only completes a step after
/// a full, valid four-phase sequence.
#[derive(Debug, Clone)]
pub struct QuadratureDecoder {
    state: u8,
    invert: bool,
}

const R_START: u8 = 0x0;
const R_CW_FINAL: u8 = 0x1;
const R_CW_BEGIN: u8 = 0x2;
const R_CW_NEXT: u8 = 0x3;
const R_CCW_BEGIN: u8 = 0x4;
const R_CCW_FINAL: u8 = 0x5;
const R_CCW_NEXT: u8 = 0x6;
const DIR_CW: u8 = 0x10;
const DIR_CCW: u8 = 0x20;

/// Rows: state. Columns: pin state `(clk << 1) | dt`.
const TABLE: [[u8; 4]; 7] = [
    [R_START, R_CW_BEGIN, R_CCW_BEGIN, R_START],
    [R_CW_NEXT, R_START, R_CW_FINAL, R_START | DIR_CW],
    [R_CW_NEXT, R_CW_BEGIN, R_START, R_START],
    [R_CW_NEXT, R_CW_BEGIN, R_CW_FINAL, R_START],
    [R_CCW_NEXT, R_START, R_CCW_BEGIN, R_START],
    [R_CCW_NEXT, R_CCW_FINAL, R_START, R_START | DIR_CCW],
    [R_CCW_NEXT, R_CCW_FINAL, R_CCW_BEGIN, R_START],
];

impl QuadratureDecoder {
    pub fn new(invert: bool) -> Self {
        Self {
            state: R_START,
            invert,
        }
    }

    /// Feed the pin levels after any edge. `Some(+1)` clockwise detent, `Some(-1)` counter-clockwise.
    pub fn update(&mut self, clk: bool, dt: bool) -> Option<i32> {
        let pins = ((clk as usize) << 1) | dt as usize;
        let next = TABLE[(self.state & 0x0f) as usize][pins];
        self.state = next;
        let dir = match next & 0x30 {
            DIR_CW => 1,
            DIR_CCW => -1,
            _ => return None,
        };
        Some(if self.invert { -dir } else { dir })
    }
}

// ------------------------------------------------------------------ modes

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KnobMode {
    #[default]
    Volume,
    Scroll,
    /// Quick timer: turn to set the minutes, click to start (another timer can already run).
    Timer,
    TimelineScrub,
    /// Playback speed of spoken audio (meeting playback): 0.05 per detent.
    Speed,
    TimerDial,
    PcWheel,
}

impl KnobMode {
    pub fn next(self) -> Self {
        match self {
            Self::Volume => Self::Scroll,
            Self::Scroll => Self::Timer,
            Self::Timer => Self::TimelineScrub,
            Self::TimelineScrub => Self::Speed,
            Self::Speed => Self::TimerDial,
            Self::TimerDial => Self::PcWheel,
            Self::PcWheel => Self::Volume,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Volume => "Volume",
            Self::Scroll => "Scroll",
            Self::Timer => "Timer",
            Self::TimelineScrub => "Timeline Scrub",
            Self::Speed => "Speed",
            Self::TimerDial => "Timer Dial",
            Self::PcWheel => "PC Wheel",
        }
    }
}

/// What the knob needs to know about the rest of the device.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KnobCtx {
    pub mode: KnobMode,
    /// 0..=100
    pub volume_pct: f32,
    pub playing: bool,
    pub pos_s: f64,
    pub dur_s: f64,
    /// Playback speed of spoken audio (0.0 = not heard yet, treated as 1.0).
    pub speed: f32,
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

/// What turning the knob does: commands / events to send and the HUD text.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rotation {
    pub commands: Vec<Command>,
    pub events: Vec<Event>,
    pub hud: String,
    /// New volume to remember right away (the echo from the music service comes later).
    pub volume_pct: Option<f32>,
    /// New position to remember right away (so fast turns add up).
    pub pos_s: Option<f64>,
    /// New playback speed to remember right away.
    pub speed: Option<f32>,
    /// New quick-timer draft (Timer mode).
    pub quick_min: Option<u32>,
}

fn clock(s: f64) -> String {
    let s = s.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Turn `steps` detents (+ clockwise) in the current mode.
pub fn rotate(ctx: &KnobCtx, steps: i32, step_pct: u32) -> Rotation {
    let mut out = Rotation::default();
    if steps == 0 {
        return out;
    }
    match ctx.mode {
        KnobMode::Volume => {
            let pct = (ctx.volume_pct + (steps * step_pct as i32) as f32)
                .clamp(0.0, 100.0)
                .round();
            out.commands.push(Command::SetVolume(pct / 100.0));
            out.hud = format!("Volume {}%", pct as u32);
            out.volume_pct = Some(pct);
        }
        KnobMode::Scroll => {
            out.commands.push(Command::KnobScroll(steps));
            out.hud = if steps > 0 {
                "Scroll down".into()
            } else {
                "Scroll up".into()
            };
        }
        KnobMode::Timer => {
            let m =
                (ctx.quick_min as i64 + steps as i64).clamp(0, QUICK_TIMER_MAX_MIN as i64) as u32;
            out.quick_min = Some(m);
            out.hud = if m == 0 {
                "Timer: turn to set minutes".into()
            } else {
                format!("Timer {m} min · click to start")
            };
        }
        KnobMode::TimelineScrub => {
            if ctx.dur_s <= 0.0 {
                out.hud = "Nothing playing".into();
            } else {
                let pos = (ctx.pos_s + 5.0 * steps as f64).clamp(0.0, ctx.dur_s);
                out.commands.push(Command::Seek(pos));
                out.hud = format!("Seek {} / {}", clock(pos), clock(ctx.dur_s));
                out.pos_s = Some(pos);
            }
        }
        KnobMode::Speed => {
            let now = if ctx.speed > 0.0 { ctx.speed } else { 1.0 };
            let next = crate::services::stretch::step_speed(now, steps);
            out.commands.push(Command::PlaybackSpeedDelta(steps));
            out.hud = format!("Speed {:.2}x", next);
            out.speed = Some(next);
        }
        KnobMode::TimerDial => {
            if ctx.timer_active {
                out.commands.push(Command::AdjustTimer {
                    delta_s: 60 * steps as i64,
                });
                out.hud = format!("Timer {:+} min", steps);
            } else {
                out.hud = "No timer running".into();
            }
        }
        KnobMode::PcWheel => {
            out.events.push(Event::PcWheel { delta: steps });
            out.hud = format!("PC wheel {:+}", steps);
        }
    }
    out
}

// ------------------------------------------------------------------ the push switch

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

// ------------------------------------------------------------------ service

enum Hw {
    Steps(i32),
    Press(KnobPress),
}

/// Start the knob: the logic task always (it also reacts to the AUX_MODE button and bus state), the
/// GPIO thread only when the chip and the lines are there.
pub fn spawn(bus: Bus, config: Arc<Config>, rt: &tokio::runtime::Handle) {
    let cfg: KnobConfig = config.section("knob");
    if !cfg.enabled {
        return;
    }
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Hw>();
    spawn_hardware(&cfg, tx.clone());

    let mut events = bus.subscribe();
    let mut commands = bus.subscribe_commands();
    rt.spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        let _tx_alive = tx; // keeps `rx` pending (not closed) when there is no hardware
        let mut ctx = KnobCtx::default();
        let mut quick = QuickTimer::default();
        loop {
            tokio::select! {
                ev = events.recv() => match ev {
                    Ok(Event::Volume(v)) => ctx.volume_pct = (v * 100.0).clamp(0.0, 100.0),
                    Ok(Event::Playing(p)) => ctx.playing = p,
                    Ok(Event::Position { pos_s, dur_s }) => { ctx.pos_s = pos_s; ctx.dur_s = dur_s; }
                    Ok(Event::PlaybackSpeed(s)) => ctx.speed = s,
                    Ok(Event::Timers(t)) => ctx.timer_active = !t.is_empty(),
                    Ok(Event::Ringing(r)) => ctx.ringing = r.is_some(),
                    Ok(Event::MeetingState { recording, .. }) => ctx.meeting_recording = recording,
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
                cmd = commands.recv() => match cmd {
                    Ok(Command::Button(Button::AuxMode, Press::Short)) => {
                        ctx.mode = ctx.mode.next();
                        quick.clear();
                        bus.emit(Event::KnobHud { mode: ctx.mode.name().into(), text: format!("Knob: {}", ctx.mode.name()) });
                    }
                    Ok(Command::Quit) => break,
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
                hw = rx.recv() => match hw {
                    // The hardware self-test screen takes the knob (it ticks "turn" and "press" off).
                    Some(Hw::Steps(n)) if crate::services::selftest::capture_knob_turn(n) => {}
                    Some(Hw::Press(_)) if crate::services::selftest::capture_knob_press() => {}
                    // In the bag (screen off under a guard) a turned knob does nothing.
                    Some(Hw::Steps(_)) if !crate::services::school::knob_turn_allowed_for(&crate::services::school::inputs()) => {}
                    // A Study Hub tool owns the knob (speed reader WPM, quiz option picking).
                    Some(Hw::Steps(n)) if crate::services::studyhub::knob_captured() => bus.send(Command::HubKnob(n)),
                    // The alarm time editor owns the knob while it is open (nothing rings then: a ringing screen covers it).
                    Some(Hw::Steps(n)) if time_edit() && !ctx.ringing => bus.send(Command::TimeDialTurn(n)),
                    Some(Hw::Steps(n)) => {
                        ctx.quick_min = quick.current(Instant::now());
                        let r = rotate(&ctx, n, cfg.step_pct);
                        if let Some(m) = r.quick_min { quick.set(m, Instant::now()); }
                        if let Some(v) = r.volume_pct { ctx.volume_pct = v; }
                        if let Some(p) = r.pos_s { ctx.pos_s = p; }
                        if let Some(s) = r.speed { ctx.speed = s; }
                        for c in r.commands { bus.send(c); }
                        for e in r.events { bus.emit(e); }
                        if !r.hud.is_empty() {
                            bus.emit(Event::KnobHud { mode: ctx.mode.name().into(), text: r.hud });
                        }
                    }
                    Some(Hw::Press(p)) => {
                        ctx.quick_min = quick.current(Instant::now());
                        ctx.time_edit = time_edit();
                        if let Some(KnobAction::StartTimer(_)) = press(&bus, p, &ctx, &crate::services::school::inputs()) {
                            quick.clear();
                        }
                    }
                    None => break,
                },
            }
        }
    });
}

/// One press of the switch: the school / carry lock rules first, the normal job otherwise.
/// A double click is "❓ Confused Here" only while a class records; in the bag one click wakes the screen.
/// Returns the normal action that ran (None when a lock rule or a Study Hub tool took the press).
pub fn press(
    bus: &Bus,
    p: KnobPress,
    ctx: &KnobCtx,
    lock: &crate::services::school::LockInputs,
) -> Option<KnobAction> {
    use crate::services::school::{knob_override, KnobOverride};
    match knob_override(p, lock) {
        // A Study Hub tool owns the knob: a click confirms the highlighted option / pauses the speed reader.
        KnobOverride::Normal
            if p == KnobPress::Short && crate::services::studyhub::knob_captured() =>
        {
            bus.send(Command::HubChip("ok".to_owned()))
        }
        KnobOverride::Normal => {
            let action = resolve_press(p, ctx);
            run_action(bus, action);
            return Some(action);
        }
        // Standby ends with the click; a guarded screen (carry mode, class recording) just lights up.
        KnobOverride::Wake if lock.standby => bus.send(Command::Standby(false)),
        KnobOverride::Wake => bus.send(Command::KnobWake),
        KnobOverride::Confused => bus.send(Command::LectureConfused),
        KnobOverride::Ignore => {}
    }
    None
}

fn run_action(bus: &Bus, action: KnobAction) {
    match action {
        KnobAction::Bookmark => {
            bus.send(Command::MeetingBookmark);
        }
        KnobAction::DismissRinging => bus.send(Command::DismissRinging),
        // The timers service answers with "Timer N min started" and the countdown on the clock.
        KnobAction::StartTimer(m) => bus.send(Command::StartTimer {
            seconds: u64::from(m) * 60,
            label: String::new(),
        }),
        KnobAction::TimeEditOk => bus.send(Command::TimeDialPress),
        KnobAction::TogglePlay => bus.send(Command::MusicTogglePlay),
        KnobAction::NextTrack => bus.send(Command::MusicNext),
        KnobAction::ToggleMute => {
            // The button handler tracks the real mute state; ask it the same way the MUTE button does.
            bus.send(Command::Button(Button::Mute, Press::Short));
        }
    }
}

fn spawn_hardware(cfg: &KnobConfig, tx: tokio::sync::mpsc::UnboundedSender<Hw>) {
    use crate::gpio::{inputs, Edge, Pull};
    let cfg = cfg.clone();
    let _ = std::thread::Builder::new()
        .name("homepot-knob".into())
        .spawn(move || {
            let Some(ab) = inputs(
                &[cfg.clk_gpio, cfg.dt_gpio],
                Pull::Up,
                Edge::Both,
                "homepot-knob",
            ) else {
                return;
            };
            let Some(sw) = inputs(&[cfg.sw_gpio], Pull::Up, Edge::None, "homepot-knob-sw") else {
                return;
            };
            tracing::info!(
                "GPIO knob active (clk={}, dt={}, sw={})",
                cfg.clk_gpio,
                cfg.dt_gpio,
                cfg.sw_gpio
            );
            let mut decoder = QuadratureDecoder::new(cfg.invert);
            let mut pins = ab.values().unwrap_or(0b11);
            let mut tracker = PressTracker::new(cfg.long_press_ms);
            loop {
                if tx.is_closed() {
                    break;
                }
                let woke = ab.wait_event(4);
                let mut steps = 0;
                if woke {
                    for e in ab.read_events() {
                        let bit = if e.offset == cfg.clk_gpio { 0 } else { 1 };
                        pins = (pins & !(1 << bit)) | ((e.rising as u64) << bit);
                        if let Some(s) = decoder.update(pins & 1 == 1, pins >> 1 & 1 == 1) {
                            steps += s;
                        }
                    }
                }
                if steps != 0 && tx.send(Hw::Steps(steps)).is_err() {
                    break;
                }
                tracker.set_double_enabled(!crate::services::meetings::recording());
                let pressed = sw.get(0).map(|high| !high).unwrap_or(false);
                if let Some(p) = tracker.update(pressed, Instant::now()) {
                    if tx.send(Hw::Press(p)).is_err() {
                        break;
                    }
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(p: KnobPress, lock: &crate::services::school::LockInputs) -> Vec<Command> {
        let bus = Bus::new();
        let mut rx = bus.subscribe_commands();
        press(&bus, p, &KnobCtx::default(), lock);
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    #[test]
    fn confused_marker_fires_only_during_a_class_recording() {
        use crate::services::school::{CarryKind, LockInputs};
        // Recording, screen off: the double click marks and does NOT wake the screen; one click wakes it.
        let rec = LockInputs {
            recording: true,
            screen_off: true,
            ..Default::default()
        };
        assert_eq!(
            sent(KnobPress::Double, &rec),
            vec![Command::LectureConfused]
        );
        assert_eq!(sent(KnobPress::Short, &rec), vec![Command::KnobWake]);
        assert_eq!(sent(KnobPress::Long, &rec), vec![]);
        // School Carry Mode without a recording: never a marker.
        for screen_off in [true, false] {
            let carry = LockInputs {
                carry: CarryKind::School,
                screen_off,
                ..Default::default()
            };
            assert_eq!(sent(KnobPress::Double, &carry), vec![]);
            assert_eq!(sent(KnobPress::Short, &carry), vec![Command::KnobWake]);
        }
        // General Carry Mode and plain home use: never a marker either.
        for lock in [
            LockInputs {
                carry: CarryKind::General,
                screen_off: true,
                ..Default::default()
            },
            LockInputs {
                carry: CarryKind::General,
                ..Default::default()
            },
            LockInputs::default(),
        ] {
            for p in [KnobPress::Short, KnobPress::Double, KnobPress::Long] {
                assert!(
                    !sent(p, &lock).contains(&Command::LectureConfused),
                    "{lock:?} {p:?}"
                );
            }
        }
        // At home the knob keeps its normal job.
        assert_eq!(
            sent(KnobPress::Double, &LockInputs::default()),
            vec![Command::MusicNext]
        );
        // Standby: one click ends it.
        assert_eq!(
            sent(
                KnobPress::Short,
                &LockInputs {
                    standby: true,
                    screen_off: true,
                    ..Default::default()
                }
            ),
            vec![Command::Standby(false)]
        );
    }

    #[test]
    fn the_double_click_window_is_400_ms() {
        assert_eq!(DOUBLE_WINDOW, Duration::from_millis(400));
        let t0 = Instant::now();
        // Second press 380 ms after the first release: a double click.
        let mut tr = PressTracker::new(700);
        let got = drive(
            &mut tr,
            t0,
            &[(0, true), (80, false), (460, true), (540, false)],
            1500,
        );
        assert_eq!(
            got.iter().map(|(_, p)| *p).collect::<Vec<_>>(),
            vec![KnobPress::Double]
        );
        // 480 ms later: two single clicks.
        let mut tr = PressTracker::new(700);
        let got = drive(
            &mut tr,
            t0,
            &[(0, true), (80, false), (600, true), (680, false)],
            2000,
        );
        assert_eq!(
            got.iter().map(|(_, p)| *p).collect::<Vec<_>>(),
            vec![KnobPress::Short, KnobPress::Short]
        );
    }

    /// Pin levels `(clk, dt)` for one clockwise detent, starting and ending at idle (both high).
    const CW: [(bool, bool); 4] = [(false, true), (false, false), (true, false), (true, true)];
    fn ccw() -> Vec<(bool, bool)> {
        CW.iter().map(|&(c, d)| (d, c)).collect()
    }

    fn run(dec: &mut QuadratureDecoder, seq: &[(bool, bool)]) -> Vec<i32> {
        seq.iter().filter_map(|&(c, d)| dec.update(c, d)).collect()
    }

    #[test]
    fn one_detent_clockwise_and_counter_clockwise() {
        let mut d = QuadratureDecoder::new(false);
        assert_eq!(run(&mut d, &CW), vec![1]);
        assert_eq!(run(&mut d, &ccw()), vec![-1]);
        // Three detents in a row.
        let seq: Vec<_> = CW.iter().cycle().take(12).copied().collect();
        assert_eq!(run(&mut d, &seq), vec![1, 1, 1]);
    }

    #[test]
    fn invert_swaps_the_direction() {
        let mut d = QuadratureDecoder::new(true);
        assert_eq!(run(&mut d, &CW), vec![-1]);
        assert_eq!(run(&mut d, &ccw()), vec![1]);
    }

    #[test]
    fn bounce_and_invalid_transitions_give_no_step() {
        let mut d = QuadratureDecoder::new(false);
        // Contact bounce: CLK flickers and falls back without the full sequence.
        assert_eq!(
            run(
                &mut d,
                &[(false, true), (true, true), (false, true), (true, true)]
            ),
            Vec::<i32>::new()
        );
        // Both pins "changing" at once from idle is not a valid quadrature move.
        assert_eq!(
            run(&mut d, &[(false, false), (true, true)]),
            Vec::<i32>::new()
        );
        // Turning half way and back is not a step.
        assert_eq!(
            run(
                &mut d,
                &[(false, true), (false, false), (false, true), (true, true)]
            ),
            Vec::<i32>::new()
        );
        // And the decoder still works afterwards.
        assert_eq!(run(&mut d, &CW), vec![1]);
    }

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    /// Hold the switch down from `from` to `to` ms, stepping every 5 ms; collect what comes out.
    fn drive(
        tr: &mut PressTracker,
        t0: Instant,
        timeline: &[(u64, bool)],
        end: u64,
    ) -> Vec<(u64, KnobPress)> {
        let mut out = Vec::new();
        let mut level = false;
        let mut i = 0;
        let mut t = 0;
        while t <= end {
            while i < timeline.len() && timeline[i].0 <= t {
                level = timeline[i].1;
                i += 1;
            }
            if let Some(p) = tr.update(level, at(t0, t)) {
                out.push((t, p));
            }
            t += 5;
        }
        out
    }

    #[test]
    fn short_double_and_long_presses() {
        let t0 = Instant::now();
        // Short: reported after the double-press window.
        let mut tr = PressTracker::new(700);
        let got = drive(&mut tr, t0, &[(100, true), (250, false)], 1000);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].1, KnobPress::Short);
        assert!(
            got[0].0 >= 250 + 350 - 10,
            "short waits for the double window: {got:?}"
        );

        // Double: two presses within 350 ms.
        let mut tr = PressTracker::new(700);
        let got = drive(
            &mut tr,
            t0,
            &[(100, true), (200, false), (350, true), (450, false)],
            1200,
        );
        assert_eq!(
            got.iter().map(|g| g.1).collect::<Vec<_>>(),
            vec![KnobPress::Double]
        );

        // Two presses too far apart are two shorts.
        let mut tr = PressTracker::new(700);
        let got = drive(
            &mut tr,
            t0,
            &[(100, true), (200, false), (800, true), (900, false)],
            1600,
        );
        assert_eq!(
            got.iter().map(|g| g.1).collect::<Vec<_>>(),
            vec![KnobPress::Short, KnobPress::Short]
        );

        // Long: fires once while held; the release adds nothing.
        let mut tr = PressTracker::new(700);
        let got = drive(&mut tr, t0, &[(100, true), (1500, false)], 2500);
        assert_eq!(
            got.iter().map(|g| g.1).collect::<Vec<_>>(),
            vec![KnobPress::Long]
        );
        assert!(got[0].0 >= 800 && got[0].0 < 900);

        // A glitch shorter than the debounce time is nothing.
        let mut tr = PressTracker::new(700);
        assert!(drive(&mut tr, t0, &[(100, true), (110, false)], 1000).is_empty());
    }

    #[test]
    fn short_is_immediate_when_double_press_is_off() {
        let t0 = Instant::now();
        let mut tr = PressTracker::new(700);
        tr.set_double_enabled(false);
        let got = drive(&mut tr, t0, &[(100, true), (200, false)], 600);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].1, KnobPress::Short);
        assert!(got[0].0 < 260, "{got:?}");
    }

    #[test]
    fn press_meaning_follows_what_is_going_on() {
        let idle = KnobCtx::default();
        assert_eq!(
            resolve_press(KnobPress::Short, &idle),
            KnobAction::TogglePlay
        );
        assert_eq!(
            resolve_press(KnobPress::Double, &idle),
            KnobAction::NextTrack
        );
        assert_eq!(
            resolve_press(KnobPress::Long, &idle),
            KnobAction::ToggleMute
        );
        let ringing = KnobCtx {
            ringing: true,
            ..Default::default()
        };
        assert_eq!(
            resolve_press(KnobPress::Short, &ringing),
            KnobAction::DismissRinging
        );
        // A recording meeting wins over everything but the long press.
        let meeting = KnobCtx {
            meeting_recording: true,
            ringing: true,
            ..Default::default()
        };
        assert_eq!(
            resolve_press(KnobPress::Short, &meeting),
            KnobAction::Bookmark
        );
        assert_eq!(
            resolve_press(KnobPress::Double, &meeting),
            KnobAction::Bookmark
        );
        assert_eq!(
            resolve_press(KnobPress::Long, &meeting),
            KnobAction::ToggleMute
        );
    }

    #[test]
    fn modes_cycle_through_all_seven() {
        let mut m = KnobMode::Volume;
        let mut seen = vec![m];
        for _ in 0..7 {
            m = m.next();
            seen.push(m);
        }
        assert_eq!(seen[7], KnobMode::Volume);
        assert_eq!(
            seen[..7].iter().map(|m| m.name()).collect::<Vec<_>>(),
            [
                "Volume",
                "Scroll",
                "Timer",
                "Timeline Scrub",
                "Speed",
                "Timer Dial",
                "PC Wheel"
            ]
        );
    }

    #[test]
    fn quick_timer_dials_minutes_and_the_click_starts_it() {
        let mut ctx = KnobCtx {
            mode: KnobMode::Timer,
            ..Default::default()
        };
        let r = rotate(&ctx, 5, 4);
        assert!(r.commands.is_empty(), "turning only sets the draft");
        assert_eq!(
            (r.quick_min, r.hud.as_str()),
            (Some(5), "Timer 5 min · click to start")
        );
        ctx.quick_min = 5;
        assert_eq!(rotate(&ctx, -9, 4).quick_min, Some(0), "never below zero");
        assert_eq!(rotate(&ctx, -9, 4).hud, "Timer: turn to set minutes");
        assert_eq!(
            rotate(
                &KnobCtx {
                    quick_min: 178,
                    ..ctx.clone()
                },
                9,
                4
            )
            .quick_min,
            Some(QUICK_TIMER_MAX_MIN)
        );

        // The click starts the timer; with nothing dialled it stays play / pause.
        assert_eq!(
            resolve_press(KnobPress::Short, &ctx),
            KnobAction::StartTimer(5)
        );
        assert_eq!(
            resolve_press(
                KnobPress::Short,
                &KnobCtx {
                    quick_min: 0,
                    ..ctx.clone()
                }
            ),
            KnobAction::TogglePlay
        );
        // Double and long presses keep their jobs.
        assert_eq!(
            resolve_press(KnobPress::Double, &ctx),
            KnobAction::NextTrack
        );
        assert_eq!(resolve_press(KnobPress::Long, &ctx), KnobAction::ToggleMute);
        // A ringing alarm: the click still dismisses it (unchanged), the draft does not start.
        assert_eq!(
            resolve_press(
                KnobPress::Short,
                &KnobCtx {
                    ringing: true,
                    ..ctx.clone()
                }
            ),
            KnobAction::DismissRinging
        );
        // Other modes ignore a leftover draft: volume and scroll are untouched.
        let vol = KnobCtx {
            mode: KnobMode::Volume,
            quick_min: 5,
            volume_pct: 50.0,
            ..Default::default()
        };
        assert_eq!(
            resolve_press(KnobPress::Short, &vol),
            KnobAction::TogglePlay
        );
        assert_eq!(rotate(&vol, 1, 4).commands, vec![Command::SetVolume(0.54)]);
        assert_eq!(
            rotate(
                &KnobCtx {
                    mode: KnobMode::Scroll,
                    ..vol
                },
                1,
                4
            )
            .commands,
            vec![Command::KnobScroll(1)]
        );
    }

    #[test]
    fn a_quick_timer_draft_goes_stale() {
        let t0 = Instant::now();
        let mut q = QuickTimer::default();
        assert_eq!(q.current(t0), 0);
        q.set(12, t0);
        assert_eq!(q.current(t0 + Duration::from_secs(9)), 12);
        assert_eq!(
            q.current(t0 + QUICK_TIMER_TTL + Duration::from_millis(1)),
            0
        );
        q.clear();
        assert_eq!(q.current(t0), 0);
    }

    #[test]
    fn the_alarm_time_editor_takes_the_click_but_never_from_a_ringing_alarm() {
        let edit = KnobCtx {
            time_edit: true,
            ..Default::default()
        };
        assert_eq!(
            resolve_press(KnobPress::Short, &edit),
            KnobAction::TimeEditOk
        );
        assert_eq!(
            resolve_press(
                KnobPress::Short,
                &KnobCtx {
                    ringing: true,
                    ..edit.clone()
                }
            ),
            KnobAction::DismissRinging
        );
        assert_eq!(
            resolve_press(KnobPress::Long, &edit),
            KnobAction::ToggleMute
        );
    }

    #[test]
    fn rotation_per_mode() {
        let mut ctx = KnobCtx {
            volume_pct: 50.0,
            pos_s: 100.0,
            dur_s: 200.0,
            timer_active: true,
            ..Default::default()
        };
        // Volume: +/- step, clamped.
        let r = rotate(&ctx, 2, 4);
        assert_eq!(r.commands, vec![Command::SetVolume(0.58)]);
        assert_eq!(r.hud, "Volume 58%");
        assert_eq!(
            rotate(
                &KnobCtx {
                    volume_pct: 98.0,
                    ..ctx.clone()
                },
                3,
                4
            )
            .commands,
            vec![Command::SetVolume(1.0)]
        );
        assert_eq!(
            rotate(
                &KnobCtx {
                    volume_pct: 3.0,
                    ..ctx.clone()
                },
                -2,
                4
            )
            .commands,
            vec![Command::SetVolume(0.0)]
        );
        // Scroll.
        ctx.mode = KnobMode::Scroll;
        assert_eq!(rotate(&ctx, -3, 4).commands, vec![Command::KnobScroll(-3)]);
        // Scrub: 5 s per detent inside the track.
        ctx.mode = KnobMode::TimelineScrub;
        assert_eq!(rotate(&ctx, 2, 4).commands, vec![Command::Seek(110.0)]);
        assert_eq!(
            rotate(
                &KnobCtx {
                    pos_s: 198.0,
                    ..ctx.clone()
                },
                5,
                4
            )
            .commands,
            vec![Command::Seek(200.0)]
        );
        assert_eq!(
            rotate(
                &KnobCtx {
                    pos_s: 3.0,
                    ..ctx.clone()
                },
                -5,
                4
            )
            .commands,
            vec![Command::Seek(0.0)]
        );
        assert!(rotate(
            &KnobCtx {
                dur_s: 0.0,
                ..ctx.clone()
            },
            1,
            4
        )
        .commands
        .is_empty());
        // Speed: 0.05 per detent through the backend's delta command, clamped like the backend.
        ctx.mode = KnobMode::Speed;
        let r = rotate(
            &KnobCtx {
                speed: 1.25,
                ..ctx.clone()
            },
            2,
            4,
        );
        assert_eq!(r.commands, vec![Command::PlaybackSpeedDelta(2)]);
        assert_eq!(r.hud, "Speed 1.35x");
        assert_eq!(rotate(&ctx, -1, 4).hud, "Speed 0.95x");
        assert_eq!(
            rotate(
                &KnobCtx {
                    speed: 1.98,
                    ..ctx.clone()
                },
                3,
                4
            )
            .speed,
            Some(2.0)
        );
        // Timer dial: one minute per detent, only with a timer.
        ctx.mode = KnobMode::TimerDial;
        assert_eq!(
            rotate(&ctx, -2, 4).commands,
            vec![Command::AdjustTimer { delta_s: -120 }]
        );
        assert!(rotate(
            &KnobCtx {
                timer_active: false,
                ..ctx.clone()
            },
            1,
            4
        )
        .commands
        .is_empty());
        // PC wheel: an event, no command.
        ctx.mode = KnobMode::PcWheel;
        let r = rotate(&ctx, 3, 4);
        assert!(r.commands.is_empty());
        assert_eq!(r.events, vec![Event::PcWheel { delta: 3 }]);
        assert!(rotate(&ctx, 0, 4).hud.is_empty());
    }

    #[test]
    fn config_defaults() {
        let c = KnobConfig::default();
        assert!(c.enabled && !c.invert);
        assert_eq!(
            (
                c.clk_gpio,
                c.dt_gpio,
                c.sw_gpio,
                c.step_pct,
                c.long_press_ms
            ),
            (23, 24, 25, 4, 700)
        );
    }
}
