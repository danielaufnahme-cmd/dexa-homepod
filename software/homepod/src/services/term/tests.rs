//! Tests of `term`.

use std::time::{Duration, Instant};

use super::*;
use crate::bus::{Bus, Event};

fn feed(s: &mut Screen, text: &str) {
    s.feed(text.as_bytes());
}

#[test]
fn prints_wraps_and_scrolls_into_scrollback() {
    let mut s = Screen::new(20, 5);
    feed(&mut s, "hello\r\nworld");
    assert_eq!(s.row_text(0), "hello");
    assert_eq!(s.row_text(1), "world");
    assert_eq!(s.cursor(), (1, 5));
    // wrap at the right edge
    let mut w = Screen::new(20, 5);
    feed(&mut w, &"x".repeat(25));
    assert_eq!(w.row_text(0).len(), 20);
    assert_eq!(w.row_text(1), "xxxxx");
    // scrolling pushes the top line to scrollback
    let mut sc = Screen::new(20, 5);
    for i in 0..8 {
        feed(&mut sc, &format!("line{i}\r\n"));
    }
    assert_eq!(sc.scrollback_len(), 4);
    assert_eq!(sc.row_text(0), "line4");
    let v = sc.view(2, true, "");
    assert_eq!(v.lines[0][0].text, "line2");
    assert_eq!(v.scroll_offset, 2);
    assert!(!v.cursor_visible);
}

#[test]
fn cursor_movement_and_erase() {
    let mut s = Screen::new(20, 5);
    feed(&mut s, "abcdef\x1b[3D\x1b[K");
    assert_eq!(s.row_text(0), "abc");
    feed(&mut s, "\x1b[2;4Hxy");
    assert_eq!(s.row_text(1), "   xy");
    feed(&mut s, "\x1b[2J");
    assert_eq!(s.screen_text().trim(), "");
    feed(&mut s, "\x1b[1;1Hone\x1b[2;1Htwo\x1b[1;2H\x1b[1J");
    assert_eq!(s.row_text(0), "  e");
    feed(&mut s, "\x1b[2;1H\x1b[2K");
    assert_eq!(s.row_text(1), "");
}

#[test]
fn sgr_colours_map_to_the_palette() {
    let mut s = Screen::new(20, 5);
    feed(
        &mut s,
        "\x1b[1;31mred\x1b[0m \x1b[38;5;200mx\x1b[48;2;255;0;0my\x1b[7mz\x1b[0m!",
    );
    let v = s.view(0, true, "");
    let runs = &v.lines[0];
    assert_eq!(
        (runs[0].text.as_str(), runs[0].fg, runs[0].bold),
        ("red", 1, true)
    );
    assert_eq!(runs[1].fg, DEFAULT_COLOR);
    assert_eq!(runs[2].fg, 200);
    assert_eq!(runs[3].bg, rgb_to_256(255, 0, 0));
    assert!(runs[4].inverse);
    assert_eq!(runs[5].text, "!");
    assert_eq!(rgb_to_256(255, 0, 0), 196);
    assert_eq!(palette_rgb(196), Some((255, 0, 0)));
    assert_eq!(palette_rgb(232), Some((8, 8, 8)));
    assert_eq!(palette_rgb(256), None);
    feed(&mut s, "\x1b[91mb\x1b[39m");
    assert_eq!(s.view(0, true, "").lines[0].last().unwrap().fg, 9);
}

#[test]
fn utf8_split_across_reads_and_invalid_bytes() {
    let mut s = Screen::new(20, 5);
    let bytes = "ä€".as_bytes();
    s.feed(&bytes[..1]);
    s.feed(&bytes[1..3]);
    s.feed(&bytes[3..]);
    assert_eq!(s.row_text(0), "ä€");
    s.feed(&[0xff, b'a']);
    assert_eq!(s.row_text(0), "ä€\u{FFFD}a");
}

#[test]
fn scroll_region_insert_delete_and_alt_screen() {
    let mut s = Screen::new(20, 6);
    feed(&mut s, "\x1b[1;1Ha\r\nb\r\nc\r\nd\r\ne\r\nf");
    feed(&mut s, "\x1b[2;4r\x1b[4;1H\n"); // scroll region rows 2-4
    assert_eq!(s.row_text(0), "a");
    assert_eq!(s.row_text(1), "c");
    assert_eq!(s.row_text(2), "d");
    assert_eq!(s.row_text(3), "");
    assert_eq!(s.row_text(5), "f");
    feed(&mut s, "\x1b[r\x1b[1;1H\x1b[L");
    assert_eq!(s.row_text(0), "");
    assert_eq!(s.row_text(1), "a");
    let before = s.screen_text();
    feed(&mut s, "\x1b[?1049hALT");
    assert_eq!(s.row_text(0), "ALT");
    feed(&mut s, "\x1b[?1049l");
    assert_eq!(s.screen_text(), before);
    feed(&mut s, "\x1b[?25l");
    assert!(!s.view(0, true, "").cursor_visible);
}

#[test]
fn replies_to_cursor_position_and_device_queries() {
    let mut s = Screen::new(20, 5);
    feed(&mut s, "\x1b[3;7H\x1b[6n\x1b[c");
    assert_eq!(s.take_reply(), b"\x1b[3;7R\x1b[?1;2c".to_vec());
    assert!(s.take_reply().is_empty());
}

#[test]
fn osc_title_and_charset_sequences_are_swallowed() {
    let mut s = Screen::new(20, 5);
    feed(&mut s, "\x1b]0;my title\x07\x1b(Bhi\x1b]2;x\x1b\\!");
    assert_eq!(s.title, "x");
    assert_eq!(s.row_text(0), "hi!");
}

#[test]
fn resize_keeps_the_cursor_on_screen() {
    let mut s = Screen::new(40, 10);
    for i in 0..9 {
        feed(&mut s, &format!("row{i}\r\n"));
    }
    feed(&mut s, "last");
    s.resize(30, 6);
    assert_eq!(s.size(), (30, 6));
    assert!(s.cursor().0 < 6);
    assert!(s.screen_text().contains("last"));
    assert!(s.scrollback_len() > 0);
    s.resize(1000, 1000);
    assert_eq!(s.size(), (MAX_COLS, MAX_ROWS));
}

fn wait_for(
    rx: &mut tokio::sync::broadcast::Receiver<Event>,
    f: impl Fn(&TermScreen) -> bool,
) -> Option<TermScreen> {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        match rx.try_recv() {
            Ok(Event::TermOutput(s)) if f(&s) => return Some(s),
            Ok(_) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    None
}

fn text(s: &TermScreen) -> String {
    s.lines
        .iter()
        .map(|l| l.iter().map(|r| r.text.as_str()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn real_pty_runs_echo_and_ends() {
    let bus = Bus::new();
    let mut rx = bus.subscribe();
    let svc = TermService::new(bus, &crate::config::Config::default());
    svc.open_program("/bin/echo", &["hello pty".into()], 40, 8, None)
        .unwrap();
    let s = wait_for(&mut rx, |s| !s.open && text(s).contains("hello pty"))
        .expect("echo output and close");
    assert_eq!(s.note, "closed");
    let end = Instant::now() + Duration::from_secs(3);
    while svc.is_open() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!svc.is_open());
}

#[test]
fn real_pty_cat_echoes_input_resizes_and_closes() {
    let bus = Bus::new();
    let mut rx = bus.subscribe();
    let svc = TermService::new(bus, &crate::config::Config::default());
    svc.open_program("/bin/cat", &[], 40, 8, None).unwrap();
    assert!(svc.is_open());
    svc.input(b"typed text\r");
    assert!(wait_for(&mut rx, |s| s.open && text(s).contains("typed text")).is_some());
    svc.resize(60, 12);
    assert!(wait_for(&mut rx, |s| s.open && s.cols == 60 && s.rows == 12).is_some());
    svc.close();
    let end = Instant::now() + Duration::from_secs(3);
    while svc.is_open() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!svc.is_open());
    assert!(wait_for(&mut rx, |s| !s.open).is_some());
}
