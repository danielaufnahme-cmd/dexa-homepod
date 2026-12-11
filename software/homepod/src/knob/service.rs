//! The knob service: the logic task on the bus plus the GPIO thread that feeds it.

use std::sync::Arc;
use std::time::Instant;

use crate::bus::{Bus, Button, Command, Event, Press};
use crate::config::Config;

use super::config::KnobConfig;
use super::decoder::QuadratureDecoder;
use super::mode::{time_edit, KnobCtx, QuickTimer};
use super::press::{resolve_press, KnobAction, KnobPress, PressTracker};
use super::rotate::rotate;

enum Hw {
    Steps(i32),
    Press(KnobPress),
}

/// Start the knob: the logic task always (it also reacts to the ACTION button and bus state), the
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
                    Ok(Event::Timers(t)) => ctx.timer_active = !t.is_empty(),
                    Ok(Event::Ringing(r)) => ctx.ringing = r.is_some(),
                    Ok(Event::MeetingState { recording, .. }) => ctx.meeting_recording = recording,
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
                cmd = commands.recv() => match cmd {
                    Ok(Command::Button(Button::Action, Press::Short)) if crate::buttons::current_action() == "knob_mode" => {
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
                        for c in r.commands { bus.send(c); }
                        if !r.hud.is_empty() {
                            bus.emit(Event::KnobHud { mode: ctx.mode.name().into(), text: r.hud });
                        }
                    }
                    Some(Hw::Press(p)) => {
                        ctx.quick_min = quick.current(Instant::now());
                        ctx.time_edit = time_edit();
                        if let Some(KnobAction::StartTimer(_)) = dispatch_press(&bus, p, &ctx, &crate::services::school::inputs()) {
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
pub(super) fn dispatch_press(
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
        .name("homepod-knob".into())
        .spawn(move || {
            let Some(ab) = inputs(
                &[cfg.clk_gpio, cfg.dt_gpio],
                Pull::Up,
                Edge::Both,
                "homepod-knob",
            ) else {
                return;
            };
            let Some(sw) = inputs(&[cfg.sw_gpio], Pull::Up, Edge::None, "homepod-knob-sw") else {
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
