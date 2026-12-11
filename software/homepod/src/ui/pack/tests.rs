//! Tests of `pack`.

use std::path::Path;

use crate::bus::{MeetingDetail, PowerInfo, SystemStats, UiPrefs};

use super::*;

#[test]
fn screen_text_parses_and_rejects_nonsense() {
    assert_eq!(parse_screen("800x480"), Some((800, 480)));
    assert_eq!(parse_screen(" 480X320 "), Some((480, 320)));
    assert_eq!(parse_screen("800"), None);
    assert_eq!(parse_screen("0x0"), None);
    assert_eq!(parse_screen("axb"), None);
    assert!((scale_for(720) - 1.8).abs() < 1e-6);
    assert!((scale_for(480) - 1.2).abs() < 1e-6);
    assert!((scale_for(320) - 0.8).abs() < 1e-6);
}

/// The simulator / desktop window: its logical size times the scale is exactly the screen, at every
/// supported size and also with a user `SLINT_SCALE_FACTOR` (the GPU window is re-sized to `screen`
/// in physical px, which must describe the same window as this logical size).
#[test]
fn window_logical_size_times_scale_is_the_screen() {
    for screen in SCREENSHOT_SIZES {
        for scale in [scale_for(screen.1), 1.0, 2.0, 1.25] {
            let (w, h) = logical_window_size(screen, scale);
            assert!(
                (w * scale - screen.0 as f32).abs() < 0.01,
                "{screen:?} @ {scale}"
            );
            assert!(
                (h * scale - screen.1 as f32).abs() < 0.01,
                "{screen:?} @ {scale}"
            );
        }
        let (_, h) = logical_window_size(screen, scale_for(screen.1));
        assert!(
            (h - LOGICAL_HEIGHT).abs() < 0.01,
            "{screen:?} is {LOGICAL_HEIGHT} logical px tall"
        );
    }
    // A broken scale never divides by zero.
    assert_eq!(logical_window_size((800, 480), 0.0), (800.0, 480.0));
}

#[test]
fn prefs_change_one_field_and_reject_bad_values() {
    let d = UiPrefs::default();
    assert_eq!(
        pref_with(&d, "clock_face", "analog").unwrap().clock_face,
        "analog"
    );
    assert!(
        pref_with(&d, "clock_face", "neon").is_none(),
        "removed face"
    );
    assert!(pref_with(&d, "clock_face", "sundial").is_none());
    assert!(pref_with(&d, "slideshow", "true").unwrap().slideshow);
    assert!(pref_with(&d, "slideshow", "maybe").is_none());
    assert_eq!(
        pref_with(&d, "slideshow_interval_s", "20")
            .unwrap()
            .slideshow_interval_s,
        20
    );
    // Removed settings are refused, not guessed.
    assert!(pref_with(&d, "anti_oversleep", "true").is_none());
    assert!(pref_with(&d, "health_coach", "true").is_none());
    assert!(
        pref_with(&d, "auto_location", "true")
            .unwrap()
            .auto_location
    );
    assert_eq!(
        d.carry_profile, "school",
        "School Carry is the default Carry profile"
    );
    assert_eq!(
        pref_with(&d, "carry_profile", "carry")
            .unwrap()
            .carry_profile,
        "carry"
    );
    assert!(
        pref_with(&d, "carry_profile", "travel").is_none(),
        "Travel Mode is a switch, not a profile"
    );
    assert!(pref_with(&d, "carry_profile", "").is_none());
    assert!(pref_with(&d, "nope", "true").is_none());
}

#[test]
fn power_and_system_text() {
    let mut p = PowerInfo {
        available: true,
        percent: 82.4,
        voltage: 7.92,
        current_a: 0.934,
        watts: 7.4,
        charging: false,
        runtime_min: Some(192),
        cycles: 41,
    };
    assert_eq!(power_text(&p), "7.4 W · 3:12 left");
    let rows: Vec<_> = battery_rows(&p).into_iter().map(|r| r.0).collect();
    assert_eq!(
        rows,
        ["Charge", "Runtime", "Power"],
        "no voltage, current or cycles"
    );
    assert_eq!(battery_rows(&p)[1], ("Runtime", "3:12 left".to_string()));
    p.charging = true;
    p.runtime_min = None;
    assert_eq!(power_text(&p), "7.4 W · charging");
    p.charging = false;
    assert_eq!(power_text(&p), "7.4 W");
    p.available = false;
    assert!(battery_rows(&p).is_empty());

    assert_eq!(format_disk(11_469), "11.2 GB");
    assert_eq!(format_disk(512), "512 MB");
    let rows = system_rows(&SystemStats {
        ip: String::new(),
        ..SystemStats::default()
    });
    let names: Vec<_> = rows.iter().map(|r| r.0).collect();
    assert_eq!(
        names,
        ["CPU temp", "Memory", "Wi-Fi", "Disk free", "IP"],
        "no load or uptime"
    );
    assert_eq!(rows[4].1, "—");
}

#[test]
fn radar_text_for_the_stats_card() {
    use crate::bus::TargetKind;
    assert_eq!(radar_text(false, TargetKind::Empty, 0), "");
    assert_eq!(radar_text(true, TargetKind::Person, 120), "person 120 cm");
    assert_eq!(radar_text(true, TargetKind::UnknownDark, 0), "unknown dark");
}

#[test]
fn meeting_durations_and_action_rows() {
    assert_eq!(format_meeting_duration(0), "0 s");
    assert_eq!(format_meeting_duration(45), "45 s");
    assert_eq!(format_meeting_duration(60), "1 min");
    assert_eq!(format_meeting_duration(42 * 60 + 59), "42 min");
    assert_eq!(format_meeting_duration(3600 + 5 * 60), "1 h 05 min");
    let d = MeetingDetail {
        action_items: vec![" Call Marta ".into(), "".into(), "Book room".into()],
        ..Default::default()
    };
    let rows = meeting_actions(&d, |i| i == 2);
    // Empty items keep their slot: the index is what the reminder command carries.
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].text, "Call Marta");
    assert!(!rows[0].added && rows[2].added);
}

#[test]
fn touch_targets_hit_and_miss() {
    let (dx, dy) = touch_offset(0, 0.08, 0.12, 533.0, 320.0).unwrap();
    assert!(dx.hypot(dy) < 0.01);
    let (dx, dy) = touch_offset(4, 0.6, 0.5, 480.0, 320.0).unwrap();
    assert!((dx - 48.0).abs() < 0.01 && dy.abs() < 0.01);
    assert!(dx.hypot(dy) > TOUCH_HIT_RADIUS);
    assert!(touch_offset(5, 0.5, 0.5, 480.0, 320.0).is_none());
}

#[test]
fn photos_are_cover_cropped_and_mirrored() {
    // Left half red, right half blue.
    let mut src = image::RgbImage::new(200, 100);
    for (x, _, p) in src.enumerate_pixels_mut() {
        *p = if x < 100 {
            image::Rgb([200, 0, 0])
        } else {
            image::Rgb([0, 0, 200])
        };
    }
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(src)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();

    let plain = decode_cover_crop(png.get_ref(), 80, 48, false).unwrap();
    assert_eq!((plain.width(), plain.height()), (80, 48));
    assert!(plain.as_slice()[0].r > 150 && plain.as_slice()[79].b > 150);
    let flipped = decode_cover_crop(png.get_ref(), 80, 48, true).unwrap();
    assert!(flipped.as_slice()[0].b > 150 && flipped.as_slice()[79].r > 150);
    assert!(decode_cover_crop(b"not a picture", 80, 48, false).is_none());
    assert!(load_image_file("/nonexistent/qr.png").is_none());
    assert!(list_photos(Path::new("/nonexistent/photos")).is_empty());
}
