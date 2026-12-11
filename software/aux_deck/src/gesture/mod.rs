//! Touchpad gesture engine: tap vs drag, two-finger tap, scroll and pinch, pointer acceleration.
//! Pure: feed contacts in (id, x, y, time in ms), get pointer actions out.

use crate::keys::{BTN_LEFT, BTN_RIGHT};

#[derive(Clone, Copy, Debug)]
pub struct PadConfig {
    /// A contact must travel farther than this (px) before it counts as a drag.
    pub tap_slop: f32,
    /// A touch shorter than this (ms) is a tap.
    pub tap_max_ms: u64,
    /// Full-surface mode only: a still touch held this long (ms) is a right click.
    pub long_press_ms: u64,
    pub base_gain: f32,
    pub scroll_px_per_notch: f32,
    /// Touch-style scrolling: content follows the finger.
    pub natural_scroll: bool,
    /// Two fingers: the distance between them must change by this much (px) before it counts as a pinch.
    pub pinch_slop: f32,
    /// One zoom step per this much change of the finger distance (px).
    pub pinch_px_per_step: f32,
}

impl Default for PadConfig {
    fn default() -> Self {
        PadConfig {
            tap_slop: 10.0,
            tap_max_ms: 300,
            long_press_ms: 550,
            base_gain: 1.4,
            scroll_px_per_notch: 26.0,
            natural_scroll: true,
            pinch_slop: 16.0,
            pinch_px_per_step: 40.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Surface {
    /// The touchpad bar: every tap is a left click.
    Bar,
    /// The whole screen: a tap in the right third is a right click. `width` is the screen width in px.
    Full { width: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Out {
    Move(i32, i32),
    /// (horizontal, vertical) wheel notches.
    Wheel(i32, i32),
    /// A complete click of this button (down + up).
    Click(u16),
    /// Pinch zoom steps: positive = fingers apart (zoom in), negative = together. The caller sends Ctrl + wheel.
    Zoom(i32),
}

/// What two fingers on the pad are doing, decided once per two-finger touch.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Multi {
    Undecided,
    Scroll,
    Pinch,
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

fn mid(a: (f32, f32), b: (f32, f32)) -> (f32, f32) {
    ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
}

#[derive(Clone, Copy)]
struct Contact {
    id: u32,
    start: (f32, f32),
    pos: (f32, f32),
    last_t: u64,
    moved: bool,
}

pub struct Pad {
    cfg: PadConfig,
    surface: Surface,
    scroll_mode: bool,
    contacts: Vec<Contact>,
    t0: u64,
    max_contacts: usize,
    any_moved: bool,
    move_rem: (f32, f32),
    scroll_rem: (f32, f32),
    multi: Multi,
    /// Finger distance and centre when the second finger came down / at the last move.
    d0: f32,
    last_d: f32,
    c0: (f32, f32),
    last_c: (f32, f32),
    zoom_rem: f32,
}

/// Pointer acceleration: slow movement is 1:1, fast movement is amplified up to 3.5x.
pub fn accel_gain(speed_px_per_ms: f32) -> f32 {
    1.0 + ((speed_px_per_ms - 0.25).max(0.0) * 1.6).min(2.5)
}

impl Pad {
    pub fn new(cfg: PadConfig, surface: Surface) -> Pad {
        Pad {
            cfg,
            surface,
            scroll_mode: false,
            contacts: Vec::new(),
            t0: 0,
            max_contacts: 0,
            any_moved: false,
            move_rem: (0.0, 0.0),
            scroll_rem: (0.0, 0.0),
            multi: Multi::Undecided,
            d0: 0.0,
            last_d: 0.0,
            c0: (0.0, 0.0),
            last_c: (0.0, 0.0),
            zoom_rem: 0.0,
        }
    }

    pub fn set_surface(&mut self, s: Surface) {
        self.surface = s;
    }

    /// With a single finger only (no multi-touch in the toolkit), this makes one-finger drags scroll.
    pub fn set_scroll_mode(&mut self, on: bool) {
        self.scroll_mode = on;
    }

    pub fn down(&mut self, id: u32, x: f32, y: f32, t: u64) {
        if self.contacts.is_empty() {
            self.t0 = t;
            self.max_contacts = 0;
            self.any_moved = false;
            self.move_rem = (0.0, 0.0);
            self.scroll_rem = (0.0, 0.0);
        }
        self.contacts.retain(|c| c.id != id);
        self.contacts.push(Contact {
            id,
            start: (x, y),
            pos: (x, y),
            last_t: t,
            moved: false,
        });
        self.max_contacts = self.max_contacts.max(self.contacts.len());
        if self.contacts.len() == 2 {
            let (a, b) = (self.contacts[0].pos, self.contacts[1].pos);
            self.multi = Multi::Undecided;
            self.d0 = dist(a, b);
            self.last_d = self.d0;
            self.c0 = mid(a, b);
            self.last_c = self.c0;
            self.zoom_rem = 0.0;
            self.scroll_rem = (0.0, 0.0);
        }
    }

    /// Two or more fingers moved: pinch or scroll, decided by what changes first (distance or centre).
    fn moved_multi(&mut self) -> Vec<Out> {
        let (a, b) = (self.contacts[0].pos, self.contacts[1].pos);
        let (d, c) = (dist(a, b), mid(a, b));
        if self.multi == Multi::Undecided {
            let dd = (d - self.d0).abs();
            let ct = dist(c, self.c0);
            if dd >= self.cfg.pinch_slop && dd >= ct * 1.5 {
                self.multi = Multi::Pinch;
            } else if ct >= self.cfg.tap_slop && ct > dd {
                self.multi = Multi::Scroll;
            } else {
                return vec![];
            }
        }
        if self.multi == Multi::Pinch {
            self.zoom_rem += d - self.last_d;
            self.last_d = d;
            let step = self.cfg.pinch_px_per_step.max(1.0);
            let n = (self.zoom_rem / step).trunc();
            self.zoom_rem -= n * step;
            return if n != 0.0 {
                vec![Out::Zoom(n as i32)]
            } else {
                vec![]
            };
        }
        let sign = if self.cfg.natural_scroll { 1.0 } else { -1.0 };
        self.scroll_rem.0 += (c.0 - self.last_c.0) * sign;
        self.scroll_rem.1 += (c.1 - self.last_c.1) * sign;
        self.last_c = c;
        let per = self.cfg.scroll_px_per_notch;
        let (nx, ny) = (
            (self.scroll_rem.0 / per).trunc(),
            (self.scroll_rem.1 / per).trunc(),
        );
        self.scroll_rem.0 -= nx * per;
        self.scroll_rem.1 -= ny * per;
        if nx != 0.0 || ny != 0.0 {
            // Finger moving down (+y) with natural scroll = wheel up (+).
            vec![Out::Wheel(nx as i32, ny as i32)]
        } else {
            vec![]
        }
    }

    pub fn moved(&mut self, id: u32, x: f32, y: f32, t: u64) -> Vec<Out> {
        let n = self.contacts.len();
        let slop = self.cfg.tap_slop;
        let Some(c) = self.contacts.iter_mut().find(|c| c.id == id) else {
            return vec![];
        };
        let (dx, dy) = (x - c.pos.0, y - c.pos.1);
        let dt = t.saturating_sub(c.last_t).max(1) as f32;
        c.pos = (x, y);
        c.last_t = t;
        let travel = ((x - c.start.0).powi(2) + (y - c.start.1).powi(2)).sqrt();
        if !c.moved {
            if travel <= slop {
                return vec![];
            }
            c.moved = true;
        }
        self.any_moved = true;
        if n >= 2 {
            return self.moved_multi();
        }
        // The last finger of a two-finger touch must not turn into a pointer move.
        if self.max_contacts >= 2 {
            return vec![];
        }
        if self.scroll_mode {
            let sign = if self.cfg.natural_scroll { 1.0 } else { -1.0 };
            self.scroll_rem.0 += dx * sign;
            self.scroll_rem.1 += dy * sign;
            let per = self.cfg.scroll_px_per_notch;
            let (nx, ny) = (
                (self.scroll_rem.0 / per).trunc(),
                (self.scroll_rem.1 / per).trunc(),
            );
            self.scroll_rem.0 -= nx * per;
            self.scroll_rem.1 -= ny * per;
            if nx != 0.0 || ny != 0.0 {
                // Finger moving down (+y) with natural scroll = wheel up (+).
                return vec![Out::Wheel(nx as i32, ny as i32)];
            }
            return vec![];
        }
        let gain = accel_gain((dx * dx + dy * dy).sqrt() / dt) * self.cfg.base_gain;
        self.move_rem.0 += dx * gain;
        self.move_rem.1 += dy * gain;
        let (ix, iy) = (self.move_rem.0.trunc(), self.move_rem.1.trunc());
        self.move_rem.0 -= ix;
        self.move_rem.1 -= iy;
        if ix != 0.0 || iy != 0.0 {
            vec![Out::Move(ix as i32, iy as i32)]
        } else {
            vec![]
        }
    }

    pub fn up(&mut self, id: u32, x: f32, t: u64) -> Vec<Out> {
        self.contacts.retain(|c| c.id != id);
        if !self.contacts.is_empty() {
            return vec![];
        }
        if self.any_moved {
            return vec![];
        }
        let held = t.saturating_sub(self.t0);
        if self.max_contacts >= 2 {
            return if held <= self.cfg.tap_max_ms {
                vec![Out::Click(BTN_RIGHT)]
            } else {
                vec![]
            };
        }
        let right_third = matches!(self.surface, Surface::Full { width } if x >= width * 2.0 / 3.0);
        if held <= self.cfg.tap_max_ms {
            vec![Out::Click(if right_third { BTN_RIGHT } else { BTN_LEFT })]
        } else if matches!(self.surface, Surface::Full { .. }) && held >= self.cfg.long_press_ms {
            vec![Out::Click(BTN_RIGHT)]
        } else {
            vec![]
        }
    }
}

#[cfg(test)]
mod tests;
