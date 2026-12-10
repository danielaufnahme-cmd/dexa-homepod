//! Multi-touch routing for the touchpad. Pure: no window, no clock.
//!
//! Slint's `TouchArea` reports one pointer. The winit backend also gives every raw touch point (`WindowEvent::Touch`
//! with an id), which `main.rs` feeds in through [`Router::raw`]. Slint's own pad events arrive through
//! [`Router::pointer`] as before. While raw touches are live, the raw stream drives the pad (so a second finger can join
//! and the first finger's pointer events are not counted twice). When no raw touch was ever seen (a mouse, a desktop
//! build, a toolkit without touch events) the pointer events drive the pad unchanged: one finger, buttons as fallback.

/// Where a second finger may land, relative to the first, to join a pad gesture (logical px). A finger farther away is
/// someone typing, not part of the gesture. (7 inch at 1280 px is about 85 px/cm: 420 px is about 5 cm.)
pub const JOIN_RADIUS: f32 = 420.0;
/// How near (logical px) a raw touch must be to Slint's pad-down position to be the finger that pressed the pad.
const MATCH_RADIUS: f32 = 48.0;
/// Fingers the pad uses (the gesture engine knows pinch and scroll for two).
const MAX_PAD_FINGERS: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Start,
    Move,
    /// Lifted or cancelled.
    End,
}

/// What to do to the pad `source` (0 = touchpad bar, 1 = whole-screen mode); ids are 0 and 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PadCall {
    Down {
        source: usize,
        id: u32,
        x: f32,
        y: f32,
    },
    Move {
        source: usize,
        id: u32,
        x: f32,
        y: f32,
    },
    Up {
        source: usize,
        id: u32,
        x: f32,
    },
}

#[derive(Clone, Copy, Debug)]
struct Live {
    id: u64,
    pos: (f32, f32),
}

struct Session {
    source: usize,
    /// Raw ids of the pad's fingers, in pad-id order. Empty with `legacy`.
    ids: Vec<u64>,
    origin: (f32, f32),
    /// Driven by Slint's pointer events (no raw touch matched).
    legacy: bool,
}

#[derive(Default)]
pub struct Router {
    live: Vec<Live>,
    raw_seen: bool,
    session: Option<Session>,
}

fn near(a: (f32, f32), b: (f32, f32), r: f32) -> bool {
    (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2) <= r * r
}

impl Router {
    pub fn new() -> Router {
        Router::default()
    }

    /// Has a raw touch ever been seen? (Runtime check: false on a desktop with a mouse.)
    #[cfg(test)]
    pub fn multitouch_live(&self) -> bool {
        self.raw_seen
    }

    fn in_session(&self, id: u64) -> Option<(usize, u32)> {
        let s = self.session.as_ref()?;
        s.ids
            .iter()
            .position(|&i| i == id)
            .map(|k| (s.source, k as u32))
    }

    /// One raw touch point (logical px).
    pub fn raw(&mut self, phase: Phase, id: u64, x: f32, y: f32) -> Vec<PadCall> {
        self.raw_seen = true;
        match phase {
            Phase::Start => {
                self.live.retain(|t| t.id != id);
                self.live.push(Live { id, pos: (x, y) });
                if let Some(s) = self.session.as_mut() {
                    if !s.legacy
                        && s.ids.len() < MAX_PAD_FINGERS
                        && near(s.origin, (x, y), JOIN_RADIUS)
                    {
                        s.ids.push(id);
                        return vec![PadCall::Down {
                            source: s.source,
                            id: (s.ids.len() - 1) as u32,
                            x,
                            y,
                        }];
                    }
                }
                vec![]
            }
            Phase::Move => {
                if let Some(t) = self.live.iter_mut().find(|t| t.id == id) {
                    t.pos = (x, y);
                }
                self.in_session(id)
                    .map(|(source, k)| {
                        vec![PadCall::Move {
                            source,
                            id: k,
                            x,
                            y,
                        }]
                    })
                    .unwrap_or_default()
            }
            Phase::End => {
                self.live.retain(|t| t.id != id);
                let Some((source, k)) = self.in_session(id) else {
                    return vec![];
                };
                let out = vec![PadCall::Up { source, id: k, x }];
                // The pad session is over when its last finger is up; ids stay so a late finger cannot rejoin.
                if let Some(s) = self.session.as_mut() {
                    s.ids[k as usize] = u64::MAX;
                    if s.ids.iter().all(|&i| i == u64::MAX) {
                        self.session = None;
                    }
                }
                out
            }
        }
    }

    /// One pad event from Slint: kind 0 down, 1 move, 2 up; `source` 0 = bar, 1 = whole screen; logical px.
    pub fn pointer(&mut self, kind: i32, source: usize, x: f32, y: f32) -> Vec<PadCall> {
        match kind {
            0 => {
                let taken: Vec<u64> = self
                    .session
                    .iter()
                    .flat_map(|s| s.ids.iter().copied())
                    .collect();
                let hit = self
                    .live
                    .iter()
                    .filter(|t| !taken.contains(&t.id) && near(t.pos, (x, y), MATCH_RADIUS))
                    .min_by(|a, b| {
                        let d = |t: &Live| (t.pos.0 - x).powi(2) + (t.pos.1 - y).powi(2);
                        d(a).total_cmp(&d(b))
                    });
                match (self.raw_seen, hit) {
                    (true, Some(t)) => {
                        self.session = Some(Session {
                            source,
                            ids: vec![t.id],
                            origin: t.pos,
                            legacy: false,
                        });
                        vec![PadCall::Down {
                            source,
                            id: 0,
                            x,
                            y,
                        }]
                    }
                    _ => {
                        self.session = Some(Session {
                            source,
                            ids: Vec::new(),
                            origin: (x, y),
                            legacy: true,
                        });
                        vec![PadCall::Down {
                            source,
                            id: 0,
                            x,
                            y,
                        }]
                    }
                }
            }
            1 => match &self.session {
                Some(s) if s.legacy => vec![PadCall::Move {
                    source: s.source,
                    id: 0,
                    x,
                    y,
                }],
                _ => vec![],
            },
            _ => match &self.session {
                Some(s) if s.legacy => {
                    let source = s.source;
                    self.session = None;
                    vec![PadCall::Up { source, id: 0, x }]
                }
                // Raw-driven: the raw End already lifted it. If it was lost, close the session when nothing is touching.
                Some(_) if self.live.is_empty() => self.reset(),
                _ => vec![],
            },
        }
    }

    /// Lift every pad finger (window lost focus, touch cancelled by the compositor).
    pub fn reset(&mut self) -> Vec<PadCall> {
        self.live.clear();
        let Some(s) = self.session.take() else {
            return vec![];
        };
        if s.legacy {
            return vec![PadCall::Up {
                source: s.source,
                id: 0,
                x: s.origin.0,
            }];
        }
        s.ids
            .iter()
            .enumerate()
            .filter(|(_, &i)| i != u64::MAX)
            .map(|(k, _)| PadCall::Up {
                source: s.source,
                id: k as u32,
                x: s.origin.0,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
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
}
