//! Tests of `knob`.

use crate::bus::{Bus, Command};

use std::time::{Duration, Instant};

use super::decoder::QuadratureDecoder;
use super::mode::{QUICK_TIMER_MAX_MIN, QUICK_TIMER_TTL};
use super::press::{PressTracker, DOUBLE_WINDOW};
use super::service::dispatch_press;
use super::*;

fn sent(p: KnobPress, lock: &crate::services::school::LockInputs) -> Vec<Command> {
    let bus = Bus::new();
    let mut rx = bus.subscribe_commands();
    dispatch_press(&bus, p, &KnobCtx::default(), lock);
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
fn modes_cycle_through_exactly_the_kept_four() {
    let mut m = KnobMode::Volume;
    let mut seen = vec![m];
    for _ in 0..4 {
        m = m.next();
        seen.push(m);
    }
    assert_eq!(
        seen[4],
        KnobMode::Volume,
        "the cycle closes after four modes"
    );
    assert_eq!(
        seen[..4].iter().map(|m| m.name()).collect::<Vec<_>>(),
        ["Volume", "Scroll", "Timer", "Timer Dial"]
    );
    // A ringing alarm is still dismissed by a click (and a double click) in every kept mode.
    for mode in &seen[..4] {
        let ringing = KnobCtx {
            mode: *mode,
            ringing: true,
            quick_min: 5,
            ..Default::default()
        };
        assert_eq!(
            resolve_press(KnobPress::Short, &ringing),
            KnobAction::DismissRinging,
            "{mode:?}"
        );
        assert_eq!(
            resolve_press(KnobPress::Double, &ringing),
            KnobAction::DismissRinging,
            "{mode:?}"
        );
    }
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
