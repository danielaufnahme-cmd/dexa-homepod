//! Golden screenshot test: about 30 key screens at the device size (1280x720), drawn offscreen with the
//! screenshot code, a frozen animation clock and a fixed demo "now", compared with the pictures in
//! `tests/golden/` (stored at half size, 640x360, to keep the repository small).
//!
//! Regenerate after an intended UI change (one line, from `software/`):
//!
//! ```text
//! HOMEPOD_UPDATE_GOLDENS=1 cargo test -p homepod ui_events_and_callbacks_wire_correctly
//! ```
//!
//! A mismatch writes `<name>.png` (this run), `<name>.golden.png` and `<name>.diff.png` (changed pixels in red)
//! to a temporary folder and prints their paths. Skipped when `CI` is set: the runner's build can draw text
//! slightly differently. The fonts are the bundled ones (`assets/fonts`), so a local run does not depend on the
//! system fonts.
//!
//! Runs from `ui_events_and_callbacks_wire_correctly` (src/ui/tests.rs): Slint windows must stay on one thread.

use super::*;
use std::path::PathBuf;

/// The screens checked, by file name of `--render-screenshots`.
pub(super) const GOLDEN_SCREENS: &[&str] = &[
    "00_start_screen.png",
    "01_clock_day.png",
    "02_clock_night.png",
    "03_clock_mini_player.png",
    "04_player_cover.png",
    "05_timer_countdown.png",
    "06_alarm_ringing.png",
    "08_voice_listening_speaking.png",
    "12_face_analog.png",
    "15_card_now_playing.png",
    "16_card_today.png",
    "21_settings_display.png",
    "22_settings_modes.png",
    "40_slide_home.png",
    "41_slide_pc.png",
    "41b_slide_pc_offline.png",
    "42_slide_notifications.png",
    "43_weather_rain.png",
    "43d_weather_clear_day.png",
    "44_cheatsheet_pinout.png",
    "45_deck.png",
    "46_markets.png",
    "46b_markets_keyboard.png",
    "47_slide_tools.png",
    "60_tools_launcher.png",
    "67d_tool_selftest.png",
    "67f_tool_health.png",
    "73_pin_pad.png",
    "80_tool_alarms.png",
    "80d_tool_alarms_time_editor.png",
];

/// Stored size of a golden picture.
const GOLDEN_W: u32 = 640;
const GOLDEN_H: u32 = 360;
/// A pixel differs when one channel is off by more than this (0-255).
const PIXEL_TOLERANCE: u8 = 24;
/// A screen fails when more than this share of its pixels differ.
const MAX_DIFF_SHARE: f64 = 0.003;

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
}

/// Render the golden screens into `out` (full size).
fn render_golden(out: &Path) -> Result<()> {
    let (pw, ph) = pack::DEFAULT_SCREEN;
    let window = ensure_offscreen_platform(pw, ph);
    let old_scale = pack::ui_scale();
    pack::set_ui_scale(pack::scale_for(ph));
    let w = MainWindow::new().context("create MainWindow for golden test")?;
    w.set_animations_enabled(false);
    w.show().context("show golden MainWindow")?;
    set_shot_filter(Some(
        GOLDEN_SCREENS.iter().map(|s| (*s).to_owned()).collect(),
    ));
    freeze_time(Some(SHOT_CLOCK));
    fix_demo_now(true);
    let res = render_showcase(&window, &w, out, (pw, ph));
    fix_demo_now(false);
    freeze_time(None);
    set_shot_filter(None);
    pack::set_ui_scale(old_scale);
    let _ = w.hide();
    res
}

fn shrink(path: &Path) -> Result<image::RgbImage> {
    let img = image::open(path)
        .with_context(|| format!("open {}", path.display()))?
        .to_rgb8();
    Ok(image::imageops::resize(
        &img,
        GOLDEN_W,
        GOLDEN_H,
        FilterType::Triangle,
    ))
}

/// Compare two half-size pictures; `Some(diff picture, share of differing pixels)` when they differ too much.
fn compare(now: &image::RgbImage, gold: &image::RgbImage) -> Option<(image::RgbImage, f64)> {
    if now.dimensions() != gold.dimensions() {
        return Some((now.clone(), 1.0));
    }
    let mut diff = image::RgbImage::new(now.width(), now.height());
    let mut bad = 0u64;
    for (x, y, a) in now.enumerate_pixels() {
        let b = gold.get_pixel(x, y);
        let off = (0..3).any(|c| a[c].abs_diff(b[c]) > PIXEL_TOLERANCE);
        let grey = (a[0] as u16 + a[1] as u16 + a[2] as u16) / 9;
        diff.put_pixel(
            x,
            y,
            if off {
                bad += 1;
                image::Rgb([255, 0, 0])
            } else {
                image::Rgb([grey as u8; 3])
            },
        );
    }
    let share = bad as f64 / (now.width() as f64 * now.height() as f64);
    (share > MAX_DIFF_SHARE).then_some((diff, share))
}

/// The golden test itself (called from the one-thread window test).
pub(super) fn golden_screens_match() {
    if std::env::var_os("CI").is_some() {
        eprintln!("golden screenshots: skipped (CI is set)");
        return;
    }
    let tmp = std::env::temp_dir().join(format!("homepod-golden-{}", std::process::id()));
    let rendered = tmp.join("rendered");
    std::fs::create_dir_all(&rendered).unwrap();
    render_golden(&rendered).expect("render golden screens");

    let update = std::env::var_os("HOMEPOD_UPDATE_GOLDENS").is_some();
    let dir = golden_dir();
    if update {
        std::fs::create_dir_all(&dir).unwrap();
    }
    let mut failures = Vec::new();
    for name in GOLDEN_SCREENS {
        let now_path = rendered.join(name);
        assert!(
            now_path.is_file(),
            "golden screen {name} was not rendered (renamed in screenshots.rs?)"
        );
        let now = shrink(&now_path).unwrap();
        let gold_path = dir.join(name);
        if update {
            now.save(&gold_path).unwrap();
            continue;
        }
        let Ok(gold) = image::open(&gold_path).map(|i| i.to_rgb8()) else {
            failures.push(format!(
                "{name}: no golden picture at {}",
                gold_path.display()
            ));
            continue;
        };
        if let Some((diff, share)) = compare(&now, &gold) {
            let base = tmp.join(name.trim_end_matches(".png"));
            let (a, g, d) = (
                base.with_extension("png"),
                base.with_extension("golden.png"),
                base.with_extension("diff.png"),
            );
            now.save(&a).unwrap();
            gold.save(&g).unwrap();
            diff.save(&d).unwrap();
            failures.push(format!(
                "{name}: {:.2}% of pixels differ\n    now:    {}\n    golden: {}\n    diff:   {}",
                share * 100.0,
                a.display(),
                g.display(),
                d.display()
            ));
        }
    }
    let _ = std::fs::remove_dir_all(&rendered);
    if update {
        eprintln!(
            "golden screenshots: wrote {} pictures to {}",
            GOLDEN_SCREENS.len(),
            dir.display()
        );
        return;
    }
    if failures.is_empty() {
        let _ = std::fs::remove_dir(&tmp);
    }
    assert!(
        failures.is_empty(),
        "golden screenshots differ ({} of {}). If the change is intended, regenerate with\n  \
         HOMEPOD_UPDATE_GOLDENS=1 cargo test -p homepod ui_events_and_callbacks_wire_correctly\n{}",
        failures.len(),
        GOLDEN_SCREENS.len(),
        failures.join("\n")
    );
}
