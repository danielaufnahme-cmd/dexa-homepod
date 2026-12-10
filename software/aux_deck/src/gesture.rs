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
mod tests {
    use super::*;

    fn full() -> Pad {
        Pad::new(PadConfig::default(), Surface::Full { width: 1280.0 })
    }

    #[test]
    fn quick_still_touch_is_a_left_click() {
        let mut p = full();
        p.down(0, 300.0, 300.0, 0);
        assert_eq!(p.up(0, 300.0, 120), vec![Out::Click(BTN_LEFT)]);
    }

    #[test]
    fn tap_in_right_third_is_right_click_only_in_full_mode() {
        let mut p = full();
        p.down(0, 1000.0, 300.0, 0);
        assert_eq!(p.up(0, 1000.0, 100), vec![Out::Click(BTN_RIGHT)]);
        let mut bar = Pad::new(PadConfig::default(), Surface::Bar);
        bar.down(0, 1000.0, 50.0, 0);
        assert_eq!(bar.up(0, 1000.0, 100), vec![Out::Click(BTN_LEFT)]);
    }

    #[test]
    fn two_finger_tap_is_right_click() {
        let mut p = full();
        p.down(0, 100.0, 100.0, 0);
        p.down(1, 160.0, 100.0, 10);
        assert!(p.up(1, 160.0, 120).is_empty());
        assert_eq!(p.up(0, 100.0, 130), vec![Out::Click(BTN_RIGHT)]);
    }

    #[test]
    fn small_wobble_is_still_a_tap_and_a_drag_is_not() {
        let mut p = full();
        p.down(0, 100.0, 100.0, 0);
        assert!(p.moved(0, 104.0, 103.0, 20).is_empty());
        assert_eq!(p.up(0, 104.0, 100), vec![Out::Click(BTN_LEFT)]);

        p.down(0, 100.0, 100.0, 1000);
        let out = p.moved(0, 140.0, 100.0, 1020);
        assert!(matches!(out[0], Out::Move(x, 0) if x > 0));
        assert!(p.up(0, 140.0, 1050).is_empty());
    }

    #[test]
    fn slow_touch_without_motion_is_nothing_in_bar_and_right_click_when_long_in_full() {
        let mut bar = Pad::new(PadConfig::default(), Surface::Bar);
        bar.down(0, 10.0, 10.0, 0);
        assert!(bar.up(0, 10.0, 900).is_empty());
        let mut p = full();
        p.down(0, 10.0, 10.0, 0);
        assert_eq!(p.up(0, 10.0, 700), vec![Out::Click(BTN_RIGHT)]);
        p.down(0, 10.0, 10.0, 1000);
        assert!(p.up(0, 10.0, 1400).is_empty());
    }

    #[test]
    fn two_finger_drag_scrolls() {
        let mut p = full();
        p.down(0, 100.0, 100.0, 0);
        p.down(1, 160.0, 100.0, 0);
        let mut total = 0;
        for i in 1..=10 {
            let y = 100.0 + 12.0 * i as f32;
            for out in p
                .moved(0, 100.0, y, 20 * i)
                .into_iter()
                .chain(p.moved(1, 160.0, y, 20 * i))
            {
                if let Out::Wheel(_, v) = out {
                    total += v;
                }
            }
        }
        assert!(total >= 3, "scrolled {total}");
        assert!(p.up(0, 100.0, 300).is_empty());
        assert!(p.up(1, 160.0, 300).is_empty());
    }

    #[test]
    fn scroll_direction_follows_setting() {
        let mut cfg = PadConfig::default();
        cfg.natural_scroll = false;
        let mut p = Pad::new(cfg, Surface::Bar);
        p.set_scroll_mode(true);
        p.down(0, 0.0, 0.0, 0);
        let out = p.moved(0, 0.0, 60.0, 50);
        assert!(matches!(out[0], Out::Wheel(0, v) if v < 0));
    }

    #[test]
    fn acceleration_grows_with_speed_and_is_capped() {
        assert_eq!(accel_gain(0.0), 1.0);
        assert_eq!(accel_gain(0.25), 1.0);
        assert!(accel_gain(0.6) > accel_gain(0.4));
        assert_eq!(accel_gain(100.0), 3.5);
    }

    #[test]
    fn fast_swipe_moves_farther_than_slow_swipe() {
        let dist = |dt: u64| {
            let mut p = Pad::new(PadConfig::default(), Surface::Bar);
            p.down(0, 0.0, 0.0, 0);
            let mut sum = 0;
            for i in 1..=5 {
                for o in p.moved(0, 20.0 * i as f32, 0.0, dt * i) {
                    if let Out::Move(x, _) = o {
                        sum += x;
                    }
                }
            }
            sum
        };
        assert!(dist(10) > dist(100));
    }

    /// Two fingers: (x0,y0) and (x1,y1) at step i of n, feeding both contacts each step.
    fn drive(p: &mut Pad, from: [(f32, f32); 2], to: [(f32, f32); 2], steps: u64) -> Vec<Out> {
        let mut outs = Vec::new();
        for i in 1..=steps {
            let f = i as f32 / steps as f32;
            for k in 0..2 {
                let (x, y) = (
                    from[k].0 + (to[k].0 - from[k].0) * f,
                    from[k].1 + (to[k].1 - from[k].1) * f,
                );
                outs.extend(p.moved(k as u32, x, y, 20 * i));
            }
        }
        outs
    }

    fn two_down(p: &mut Pad, a: (f32, f32), b: (f32, f32)) {
        p.down(0, a.0, a.1, 0);
        p.down(1, b.0, b.1, 0);
    }

    fn zoom_total(o: &[Out]) -> i32 {
        o.iter()
            .map(|o| if let Out::Zoom(n) = o { *n } else { 0 })
            .sum()
    }

    fn wheel_total(o: &[Out]) -> (i32, i32) {
        o.iter().fold((0, 0), |a, o| {
            if let Out::Wheel(h, v) = o {
                (a.0 + h, a.1 + v)
            } else {
                a
            }
        })
    }

    #[test]
    fn fingers_moving_apart_zoom_in_and_together_zoom_out() {
        let mut p = full();
        two_down(&mut p, (500.0, 300.0), (600.0, 300.0));
        let out = drive(
            &mut p,
            [(500.0, 300.0), (600.0, 300.0)],
            [(400.0, 300.0), (700.0, 300.0)],
            10,
        );
        assert_eq!(
            zoom_total(&out),
            5,
            "200 px wider / 40 px per step: {out:?}"
        );
        assert_eq!(wheel_total(&out), (0, 0), "a pinch never scrolls");
        assert!(
            p.up(0, 400.0, 300).is_empty() && p.up(1, 700.0, 310).is_empty(),
            "no click after a pinch"
        );

        let mut p = full();
        two_down(&mut p, (400.0, 300.0), (700.0, 300.0));
        let out = drive(
            &mut p,
            [(400.0, 300.0), (700.0, 300.0)],
            [(500.0, 300.0), (600.0, 300.0)],
            10,
        );
        assert_eq!(zoom_total(&out), -5, "{out:?}");
    }

    #[test]
    fn a_diagonal_pinch_and_a_slow_pinch_both_work() {
        let mut p = full();
        two_down(&mut p, (500.0, 300.0), (560.0, 360.0));
        let out = drive(
            &mut p,
            [(500.0, 300.0), (560.0, 360.0)],
            [(440.0, 240.0), (620.0, 420.0)],
            40,
        );
        assert!(zoom_total(&out) >= 3, "{out:?}");
    }

    #[test]
    fn parallel_fingers_scroll_and_do_not_zoom() {
        let mut p = full();
        two_down(&mut p, (500.0, 200.0), (580.0, 200.0));
        let out = drive(
            &mut p,
            [(500.0, 200.0), (580.0, 200.0)],
            [(500.0, 400.0), (580.0, 400.0)],
            20,
        );
        let (h, v) = wheel_total(&out);
        assert_eq!(zoom_total(&out), 0);
        assert_eq!(h, 0);
        assert!(
            (6..=8).contains(&v),
            "200 px / 26 per notch = ~7.7 notches, got {v}"
        );
        // And sideways.
        let mut p = full();
        two_down(&mut p, (500.0, 200.0), (580.0, 200.0));
        let out = drive(
            &mut p,
            [(500.0, 200.0), (580.0, 200.0)],
            [(700.0, 200.0), (780.0, 200.0)],
            20,
        );
        assert!(wheel_total(&out).0 >= 6 && zoom_total(&out) == 0, "{out:?}");
    }

    #[test]
    fn scroll_direction_flips_without_natural_scroll() {
        let mut cfg = PadConfig::default();
        cfg.natural_scroll = false;
        let mut p = Pad::new(cfg, Surface::Bar);
        two_down(&mut p, (100.0, 100.0), (160.0, 100.0));
        let out = drive(
            &mut p,
            [(100.0, 100.0), (160.0, 100.0)],
            [(100.0, 300.0), (160.0, 300.0)],
            20,
        );
        assert!(wheel_total(&out).1 < 0, "{out:?}");
    }

    #[test]
    fn jitter_with_two_fingers_does_nothing_and_a_still_two_finger_tap_is_a_right_click() {
        let mut p = full();
        two_down(&mut p, (500.0, 300.0), (600.0, 300.0));
        let out = drive(
            &mut p,
            [(500.0, 300.0), (600.0, 300.0)],
            [(503.0, 302.0), (598.0, 299.0)],
            5,
        );
        assert!(out.is_empty(), "{out:?}");
        assert!(p.up(1, 598.0, 80).is_empty());
        assert_eq!(p.up(0, 503.0, 90), vec![Out::Click(BTN_RIGHT)]);
    }

    #[test]
    fn lifting_one_finger_after_a_gesture_does_not_move_the_pointer() {
        let mut p = full();
        two_down(&mut p, (500.0, 300.0), (580.0, 300.0));
        drive(
            &mut p,
            [(500.0, 300.0), (580.0, 300.0)],
            [(500.0, 400.0), (580.0, 400.0)],
            10,
        );
        assert!(p.up(1, 580.0, 300).is_empty());
        assert!(
            p.moved(0, 520.0, 420.0, 320).is_empty(),
            "the remaining finger is silent until all are up"
        );
        assert!(p.up(0, 520.0, 340).is_empty());
        // A fresh single touch moves the pointer again.
        p.down(0, 100.0, 100.0, 1000);
        assert!(matches!(p.moved(0, 160.0, 100.0, 1020)[0], Out::Move(..)));
    }

    #[test]
    fn a_pinch_then_a_scroll_in_the_next_touch_is_decided_again() {
        let mut p = full();
        two_down(&mut p, (500.0, 300.0), (600.0, 300.0));
        drive(
            &mut p,
            [(500.0, 300.0), (600.0, 300.0)],
            [(450.0, 300.0), (650.0, 300.0)],
            10,
        );
        p.up(0, 450.0, 400);
        p.up(1, 650.0, 400);
        two_down(&mut p, (500.0, 200.0), (580.0, 200.0));
        let out = drive(
            &mut p,
            [(500.0, 200.0), (580.0, 200.0)],
            [(500.0, 330.0), (580.0, 330.0)],
            10,
        );
        assert!(wheel_total(&out).1 >= 4 && zoom_total(&out) == 0, "{out:?}");
    }
}
