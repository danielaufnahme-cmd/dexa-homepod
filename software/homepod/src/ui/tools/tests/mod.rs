//! Tests of the Tools screens: privacy lock, settings, alarms, key encoding.
//!
//! The lock-and-settings test is one long scenario on a single window; `fixture` builds it and each file runs one stretch.

mod fixture;
mod folder_steps;
mod launcher_steps;
mod media_steps;
mod network_steps;
mod pin_steps;

use super::super::tools_demo as demo;
use super::*;
use super::{terminal::key_bytes, tunnels::build_spec};
use crate::bus::Bus;
use crate::services::tooltypes::*;
use std::time::Instant;
use tokio::sync::broadcast::Receiver;

#[test]
fn alarm_times_follow_the_clock_setting_and_the_editor_steps_wrap() {
    assert_eq!(
        alarm_time_parts(7, 5, true),
        ("07:05".to_string(), String::new())
    );
    assert_eq!(
        alarm_time_parts(0, 30, false),
        ("12:30".to_string(), "AM".to_string())
    );
    assert_eq!(
        alarm_time_parts(12, 0, false),
        ("12:00".to_string(), "PM".to_string())
    );
    assert_eq!(
        alarm_time_parts(23, 59, false),
        ("11:59".to_string(), "PM".to_string())
    );
    assert_eq!(
        step_minute_of_day(7 * 60 + 3, 5),
        7 * 60 + 5,
        "a touch step lands on five"
    );
    assert_eq!(step_minute_of_day(7 * 60 + 3, -5), 7 * 60);
    assert_eq!(step_minute_of_day(7 * 60, 5), 7 * 60 + 5);
    assert_eq!(
        step_minute_of_day(23 * 60 + 59, 1),
        0,
        "the knob wraps past midnight"
    );
    assert_eq!(step_minute_of_day(0, -1), 23 * 60 + 59);
    assert_eq!(step_minute_of_day(23 * 60 + 10, 60), 10);
    assert_eq!(step_minute_of_day(30, -60), 23 * 60 + 30);
    let a = |id, hour, minute, enabled| AlarmView {
        id,
        hour,
        minute,
        label: String::new(),
        repeat_daily: true,
        enabled,
    };
    let now = chrono::TimeZone::with_ymd_and_hms(&chrono::Local, 2026, 12, 9, 23, 0, 0).unwrap();
    assert_eq!(
        next_alarm_text(&[a(1, 7, 0, true), a(2, 6, 0, false)], now, true),
        "07:00"
    );
    assert_eq!(next_alarm_text(&[a(1, 7, 0, true)], now, false), "7:00 AM");
    assert_eq!(next_alarm_text(&[a(2, 6, 0, false)], now, true), "");
}

fn drain(rx: &mut Receiver<Command>) -> Vec<Command> {
    let mut v = Vec::new();
    while let Ok(c) = rx.try_recv() {
        v.push(c);
    }
    v
}

/// One test body: the offscreen platform is process-global, so the cases share one window.
/// Called from `ui::tests::ui_events_and_callbacks_wire_correctly`: Slint binds the platform to
/// the thread that installed it, so every window test has to run on that one test thread.
pub(crate) async fn tools_lock_and_settings_behave() {
    let mut fx = fixture::wired();
    launcher_steps::tools_and_alarms(&mut fx);
    media_steps::terminal_and_media(&mut fx);
    pin_steps::pin_pad_and_grid(&mut fx);
    folder_steps::folder_and_locked_tiles(&mut fx);
    network_steps::tunnels_ssh_and_sleep(&mut fx);
}

#[test]
fn the_carry_switch_starts_the_default_profile_and_ends_any() {
    assert_eq!(carry_switch_target("off", "school"), "school");
    assert_eq!(carry_switch_target("off", "carry"), "carry");
    assert_eq!(
        carry_switch_target("off", ""),
        "school",
        "no setting yet: School"
    );
    assert_eq!(carry_switch_target("off", "travel"), "school");
    for default in ["school", "carry"] {
        assert_eq!(carry_switch_target("school", default), "off");
        assert_eq!(carry_switch_target("carry", default), "off");
    }
}

#[test]
fn short_dir_hides_the_full_path() {
    assert_eq!(short_dir("/home/pi/Movies", "/home/pi"), "~/Movies");
    assert_eq!(
        short_dir("/home/pi/media/Series/", "/home/pi"),
        "~/media/Series"
    );
    assert_eq!(short_dir("/var/lib/homepod/Movies", "/home/pi"), "Movies");
    assert_eq!(
        short_dir("/mnt/usb/media/Movies", "/home/pi"),
        "…/media/Movies"
    );
    assert_eq!(short_dir("/srv/Movies", ""), "/srv/Movies");
}

#[test]
fn key_bytes_cover_arrows_ctrl_and_alt() {
    use slint::platform::Key;
    assert_eq!(
        key_bytes(&String::from(char::from(Key::UpArrow)), false, false),
        b"\x1b[A"
    );
    assert_eq!(key_bytes("c", true, false), vec![3]);
    assert_eq!(key_bytes("x", false, true), vec![0x1b, b'x']);
    assert_eq!(key_bytes("ä", false, false), "ä".as_bytes());
    assert!(key_bytes("", false, false).is_empty());
}
