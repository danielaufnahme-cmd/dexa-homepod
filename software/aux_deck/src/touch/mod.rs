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
mod tests;
