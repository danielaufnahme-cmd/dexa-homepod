//! Unit tests for the touch router.

use super::*;
use crate::gesture::{Out, Pad, PadConfig, Surface};
use crate::keys::{BTN_LEFT, BTN_RIGHT};

/// A synthetic touch screen: raw events first (as winit delivers them), then Slint's pointer events.
struct Rig {
    r: Router,
    pads: [Pad; 2],
    t: u64,
    outs: Vec<Out>,
}

impl Rig {
    fn new() -> Rig {
        Rig {
            r: Router::new(),
            pads: [
                Pad::new(PadConfig::default(), Surface::Bar),
                Pad::new(PadConfig::default(), Surface::Full { width: 1280.0 }),
            ],
            t: 0,
            outs: Vec::new(),
        }
    }

    fn apply(&mut self, calls: Vec<PadCall>) {
        for c in calls {
            match c {
                PadCall::Down { source, id, x, y } => self.pads[source].down(id, x, y, self.t),
                PadCall::Move { source, id, x, y } => {
                    self.outs.extend(self.pads[source].moved(id, x, y, self.t))
                }
                PadCall::Up { source, id, x } => {
                    self.outs.extend(self.pads[source].up(id, x, self.t))
                }
            }
        }
    }

    fn raw(&mut self, p: Phase, id: u64, x: f32, y: f32) {
        let c = self.r.raw(p, id, x, y);
        self.apply(c);
    }

    fn pointer(&mut self, kind: i32, x: f32, y: f32) {
        let c = self.r.pointer(kind, 0, x, y);
        self.apply(c);
    }

    /// First finger lands on the pad: winit's touch, then Slint's pad-down for it.
    fn first_down(&mut self, id: u64, x: f32, y: f32) {
        self.raw(Phase::Start, id, x, y);
        self.pointer(0, x, y);
    }

    fn first_move(&mut self, id: u64, x: f32, y: f32) {
        self.raw(Phase::Move, id, x, y);
        self.pointer(1, x, y);
    }

    fn first_up(&mut self, id: u64, x: f32, y: f32) {
        self.raw(Phase::End, id, x, y);
        self.pointer(2, x, y);
    }

    fn tick(&mut self, ms: u64) {
        self.t += ms;
    }
}

fn wheel(o: &[Out]) -> (i32, i32) {
    o.iter().fold((0, 0), |a, o| {
        if let Out::Wheel(h, v) = o {
            (a.0 + h, a.1 + v)
        } else {
            a
        }
    })
}
fn zoom(o: &[Out]) -> i32 {
    o.iter()
        .map(|o| if let Out::Zoom(n) = o { *n } else { 0 })
        .sum()
}

#[test]
fn without_raw_touches_the_pointer_events_drive_the_pad_as_before() {
    let mut r = Rig::new();
    assert!(!r.r.multitouch_live());
    r.pointer(0, 100.0, 40.0);
    r.tick(20);
    r.pointer(1, 160.0, 40.0);
    assert!(matches!(r.outs[0], Out::Move(x, 0) if x > 0));
    r.pointer(2, 160.0, 40.0);
    // A tap.
    let mut r = Rig::new();
    r.pointer(0, 100.0, 40.0);
    r.tick(80);
    r.pointer(2, 100.0, 40.0);
    assert_eq!(r.outs, vec![Out::Click(BTN_LEFT)]);
}

#[test]
fn one_finger_with_raw_touches_moves_and_taps_without_double_counting() {
    let mut r = Rig::new();
    r.first_down(7, 100.0, 40.0);
    r.tick(20);
    r.first_move(7, 160.0, 40.0);
    let moves: i32 = r
        .outs
        .iter()
        .map(|o| if let Out::Move(x, _) = o { *x } else { 0 })
        .sum();
    // 60 px in 20 ms is a fast swipe (gain 3.5 * 1.4 = 4.9, so 294): counted once; a double count would be 588.
    assert!((250..=350).contains(&moves), "{moves}");
    let n = r.outs.len();
    r.first_up(7, 160.0, 40.0);
    assert_eq!(r.outs.len(), n, "a drag ends without a click");
    let mut r = Rig::new();
    r.first_down(3, 100.0, 40.0);
    r.tick(90);
    r.first_up(3, 100.0, 40.0);
    assert_eq!(r.outs, vec![Out::Click(BTN_LEFT)]);
}

#[test]
fn two_finger_scroll_from_raw_touch_points() {
    let mut r = Rig::new();
    r.first_down(1, 500.0, 200.0);
    r.raw(Phase::Start, 2, 580.0, 200.0);
    for i in 1..=20 {
        r.tick(16);
        let y = 200.0 + 10.0 * i as f32;
        r.first_move(1, 500.0, y);
        r.raw(Phase::Move, 2, 580.0, y);
    }
    let (h, v) = wheel(&r.outs);
    assert_eq!((h, zoom(&r.outs)), (0, 0));
    assert!((6..=8).contains(&v), "200 px = ~7.7 notches, got {v}");
    let before = r.outs.len();
    r.raw(Phase::End, 2, 580.0, 400.0);
    r.first_up(1, 500.0, 400.0);
    assert_eq!(r.outs.len(), before, "no click after a scroll");
    assert!(r.r.session.is_none());
}

#[test]
fn two_finger_pinch_from_raw_touch_points() {
    let mut r = Rig::new();
    r.first_down(1, 500.0, 300.0);
    r.raw(Phase::Start, 2, 600.0, 300.0);
    for i in 1..=10 {
        r.tick(16);
        let d = 10.0 * i as f32;
        r.first_move(1, 500.0 - d, 300.0);
        r.raw(Phase::Move, 2, 600.0 + d, 300.0);
    }
    assert_eq!(
        zoom(&r.outs),
        5,
        "200 px wider / 40 px per step: {:?}",
        r.outs
    );
    assert_eq!(wheel(&r.outs), (0, 0));
    r.raw(Phase::End, 2, 700.0, 300.0);
    r.first_up(1, 400.0, 300.0);
    // Pinch in.
    let mut r = Rig::new();
    r.first_down(1, 400.0, 300.0);
    r.raw(Phase::Start, 2, 700.0, 300.0);
    for i in 1..=10 {
        r.tick(16);
        r.first_move(1, 400.0 + 10.0 * i as f32, 300.0);
        r.raw(Phase::Move, 2, 700.0 - 10.0 * i as f32, 300.0);
    }
    assert_eq!(zoom(&r.outs), -5, "{:?}", r.outs);
}

#[test]
fn two_finger_tap_is_a_right_click() {
    let mut r = Rig::new();
    r.first_down(1, 500.0, 200.0);
    r.raw(Phase::Start, 2, 560.0, 205.0);
    r.tick(80);
    r.raw(Phase::End, 2, 560.0, 205.0);
    r.first_up(1, 500.0, 200.0);
    assert_eq!(r.outs, vec![Out::Click(BTN_RIGHT)]);
}

#[test]
fn a_far_finger_is_not_part_of_the_gesture() {
    let mut r = Rig::new();
    r.first_down(1, 100.0, 40.0);
    // Someone types with the other hand, far from the pad finger.
    r.raw(Phase::Start, 2, 900.0, 600.0);
    r.tick(16);
    r.raw(Phase::Move, 2, 900.0, 640.0);
    assert!(r.outs.is_empty());
    r.raw(Phase::End, 2, 900.0, 640.0);
    r.tick(60);
    r.first_up(1, 100.0, 40.0);
    assert_eq!(
        r.outs,
        vec![Out::Click(BTN_LEFT)],
        "still a single-finger tap"
    );
}

#[test]
fn a_third_finger_is_ignored_and_a_late_finger_cannot_rejoin() {
    let mut r = Rig::new();
    r.first_down(1, 500.0, 200.0);
    r.raw(Phase::Start, 2, 560.0, 200.0);
    r.raw(Phase::Start, 3, 620.0, 200.0);
    assert_eq!(r.r.session.as_ref().unwrap().ids, vec![1, 2]);
    r.raw(Phase::End, 2, 560.0, 200.0);
    r.raw(Phase::Start, 4, 560.0, 205.0);
    assert_eq!(
        r.r.session.as_ref().unwrap().ids.len(),
        2,
        "no new finger joins a running gesture"
    );
}

#[test]
fn reset_lifts_every_finger_and_is_safe_without_a_session() {
    let mut r = Rig::new();
    assert!(r.r.reset().is_empty());
    r.first_down(1, 500.0, 200.0);
    r.raw(Phase::Start, 2, 560.0, 200.0);
    let ups = r.r.reset();
    assert_eq!(ups.len(), 2);
    assert!(r.r.session.is_none());
    // Legacy session.
    let mut l = Router::new();
    l.pointer(0, 1, 5.0, 5.0);
    assert_eq!(
        l.reset(),
        vec![PadCall::Up {
            source: 1,
            id: 0,
            x: 5.0
        }]
    );
}

#[test]
fn a_pad_finger_with_no_matching_raw_touch_falls_back_to_pointer_events() {
    let mut r = Rig::new();
    r.raw(Phase::Start, 9, 900.0, 600.0); // a finger elsewhere makes raw touches "live"
    r.pointer(0, 100.0, 40.0); // pad-down nowhere near it
    r.tick(20);
    r.pointer(1, 160.0, 40.0);
    assert!(
        matches!(r.outs.first(), Some(Out::Move(..))),
        "{:?}",
        r.outs
    );
}
