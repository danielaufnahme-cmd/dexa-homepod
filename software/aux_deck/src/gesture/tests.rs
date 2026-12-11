//! Unit tests for the touchpad gesture engine.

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
