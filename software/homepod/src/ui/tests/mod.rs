//! Tests of the UI controller: formatting, image decoding and the big event/callback wiring test.
//!
//! The wiring test is one long scenario on a single window; `fixture` builds it and each file runs one stretch.

mod cards;
mod daily_helpers;
mod fixture;
mod home;
mod input;
mod meeting_taps;
mod meetings;
mod pack_events;
mod school_suite;

use super::*;
use chrono::TimeZone;

#[test]
fn wallpaper_is_cropped_to_cover_the_screen() {
    // A wide and a tall source both come out at exactly the screen size.
    for (sw, sh) in [(800u32, 480u32), (300, 900), (480, 320)] {
        let src = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            sw,
            sh,
            image::Rgb([40, 90, 60]),
        ));
        let mut png = std::io::Cursor::new(Vec::new());
        src.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let buf = decode_wallpaper(png.get_ref(), 480, 320).expect("decodes");
        assert_eq!((buf.width(), buf.height()), (480, 320));
        assert_eq!(
            buf.as_slice()[0],
            slint::Rgb8Pixel {
                r: 40,
                g: 90,
                b: 60
            }
        );
    }
    assert!(decode_wallpaper(b"not an image", 480, 320).is_none());
}

#[test]
fn clock_formatting_24h_and_12h() {
    let dt = Local.with_ymd_and_hms(2026, 12, 7, 15, 5, 0).unwrap();
    let (t24, a24, d24) = format_clock(dt, true);
    assert_eq!(t24, "15:05");
    assert_eq!(a24, "");
    assert_eq!(d24, "Monday, Dec 7");

    let (t12, a12, _) = format_clock(dt, false);
    assert_eq!(t12, "3:05");
    assert_eq!(a12, "PM");
}

#[test]
fn duration_and_countdown_formatting() {
    assert_eq!(format_duration(94.0), "1:34");
    assert_eq!(format_duration(3661.0), "1:01:01");
    assert_eq!(format_countdown(272), "04:32");
    assert_eq!(format_countdown(3723), "01:02:03");
    assert_eq!(format_step_timer(240), "04:00 timer");
}

#[test]
fn synthetic_cover_decodes_and_extracts_palette() {
    let bytes = synthetic_cover_bytes();
    let (buf, pal) = decode_cover_image(&bytes, COVER_SIZE_PX, COVER_RADIUS_PX).unwrap();
    assert_eq!((buf.width(), buf.height()), (COVER_SIZE_PX, COVER_SIZE_PX));
    assert_eq!(buf.as_slice()[0].a, 0);
    let mid = (COVER_SIZE_PX / 2) as usize;
    assert_eq!(buf.as_slice()[mid * COVER_SIZE_PX as usize + mid].a, 255);
    assert_ne!(pal, palette::CoverPalette::FALLBACK);

    let (full, mini, pal2) = decode_cover_pair(&bytes).unwrap();
    assert_eq!(
        (full.width(), full.height()),
        (COVER_SIZE_PX, COVER_SIZE_PX)
    );
    assert_eq!(
        (mini.width(), mini.height()),
        (MINI_COVER_SIZE_PX, MINI_COVER_SIZE_PX)
    );
    assert_eq!(mini.as_slice()[0].a, 0);
    assert_eq!(pal, pal2);
}

#[test]
fn dish_photo_decodes_within_bounds() {
    let bytes = synthetic_dish_photo_bytes();
    let buf = decode_recipe_photo(&bytes).unwrap();
    assert!(buf.width() <= RECIPE_PHOTO_MAX_W);
    assert!(buf.height() <= RECIPE_PHOTO_MAX_H);
    assert_eq!(buf.as_slice()[0].a, 0);
}

/// One scenario on one window, in a fixed order: later stretches build on the state of earlier ones.
#[tokio::test]
async fn ui_events_and_callbacks_wire_correctly() {
    let mut fx = fixture::wired();
    home::clock_and_player(&mut fx);
    pack_events::pack_events(&mut fx);
    cards::cards_and_touches(&mut fx);
    meetings::meeting_events(&mut fx);
    input::input_and_slides(&mut fx);
    meeting_taps::meeting_taps(&mut fx);
    daily_helpers::daily_helpers(&mut fx);
    school_suite::school_and_pickers(&mut fx);

    fx.win.set_settings_open(false);
    pack::PackState::uninstall();

    // The other window test shares this thread (see its doc comment).
    drop(fx.win);
    super::tools::tests::tools_lock_and_settings_behave().await;
    super::school::tests::school_suite_behaves();
    super::golden::golden_screens_match();
}

#[test]
fn pc_window_uses_the_software_renderer_unless_gpu_is_asked_for() {
    if cfg!(feature = "desktop") && !cfg!(feature = "pi") {
        assert_eq!(run::desktop_backend(None, None), Some("winit-software"));
        assert_eq!(
            run::desktop_backend(None, Some("0")),
            Some("winit-software")
        );
        assert_eq!(run::desktop_backend(Some(""), None), Some("winit-software"));
        assert_eq!(
            run::desktop_backend(None, Some("1")),
            None,
            "HOMEPOD_GPU=1 opts in"
        );
        assert_eq!(
            run::desktop_backend(Some("winit-femtovg"), None),
            None,
            "explicit SLINT_BACKEND wins"
        );
    } else {
        assert_eq!(
            run::desktop_backend(None, None),
            None,
            "the Pi keeps its own renderer choice"
        );
    }
}
