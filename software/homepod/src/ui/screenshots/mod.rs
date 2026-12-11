//! `--render-screenshots`: renders every showcase screen offscreen to PNG files.
//!
//! `render_showcase` prepares the demo assets once, then each file renders one group of screens in a fixed order.

mod basic;
mod hardware;
mod home;
mod meetings;
mod photo_frame;

use super::*;

/// The frozen animation clock of the screenshots and golden tests.
pub(super) const SHOT_CLOCK: Duration = Duration::from_millis(12_500);

/// Render all showcase screens completely offscreen, once per screen size, into
/// `out_dir/1280x720/`, `out_dir/800x480/` and `out_dir/480x320/`.
pub fn render_screenshots(out_dir: &Path) -> Result<()> {
    let (w0, h0) = pack::SCREENSHOT_SIZES[0];
    let window = ensure_offscreen_platform(w0, h0);
    let w = MainWindow::new().context("create MainWindow for screenshots")?;
    w.set_animations_enabled(false);
    // A fixed animation clock: the same picture on every run (see offscreen::freeze_time).
    freeze_time(Some(SHOT_CLOCK));
    fix_demo_now(true);
    w.show().context("show offscreen MainWindow")?;
    // HOMEPOD_SHOTS_ONLY=40_slide,04_player: render only screens whose file name contains one of these.
    let only: Vec<String> = std::env::var("HOMEPOD_SHOTS_ONLY")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    if !only.is_empty() {
        set_shot_filter(Some(only));
    }
    // HOMEPOD_SHOTS=school: only the School & Learning suite, at 1280x720, straight into `out_dir`.
    if std::env::var("HOMEPOD_SHOTS").as_deref() == Ok("school") {
        std::fs::create_dir_all(out_dir)
            .with_context(|| format!("create screenshot dir {}", out_dir.display()))?;
        set_offscreen_size(&window, 1280, 720);
        pack::set_ui_scale(pack::scale_for(720));
        reset_window_defaults(&w);
        return tools_demo::render_school(&window, &w, out_dir);
    }

    // HOMEPOD_SHOTS=device: only the device size (1280x720), still into `out_dir/1280x720/`.
    let device_only = std::env::var("HOMEPOD_SHOTS").as_deref() == Ok("device");
    for (pw, ph) in pack::SCREENSHOT_SIZES {
        if device_only && (pw, ph) != pack::DEFAULT_SCREEN {
            continue;
        }
        let dir = out_dir.join(format!("{pw}x{ph}"));
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("create screenshot dir {}", dir.display()))?;
        set_offscreen_size(&window, pw, ph);
        pack::set_ui_scale(pack::scale_for(ph));
        render_showcase(&window, &w, &dir, (pw, ph))?;
    }
    Ok(())
}

/// The full player with the demo track (used by several showcase screens).
pub(super) fn show_demo_player(w: &MainWindow, cover: &Image, cover_pal: palette::CoverPalette) {
    let pal = palette::build_player_palette(Some(cover_pal), false);
    w.set_has_track(true);
    w.set_player_expanded(true);
    w.set_playing(true);
    w.set_track_title("Midnight City".into());
    w.set_track_artist("M83".into());
    w.set_track_album("Hurry Up, We're Dreaming".into());
    w.set_cover_image(cover.clone());
    w.set_has_cover_image(true);
    w.set_track_progress(0.39);
    w.set_track_pos_text("1:34".into());
    w.set_track_rem_text("-2:29".into());
    w.set_track_dur_text("4:03".into());
    w.set_player_bg(pal.bg.to_slint());
    w.set_player_surface(pal.surface.to_slint());
    w.set_player_accent(pal.accent.to_slint());
    w.set_player_text(pal.text.to_slint());
    w.set_player_muted_text(pal.muted_text.to_slint());
}

/// What every group of showcase screens needs: the window, where to write and the shared demo images.
pub(super) struct ShotCtx<'a> {
    window: &'a MinimalSoftwareWindow,
    w: &'a MainWindow,
    out_dir: &'a Path,
    screen: (u32, u32),
    cover_img: &'a Image,
    mini_cover_img: &'a Image,
    dish_img: &'a Image,
    cover_demo: &'a Image,
    mini_demo: &'a Image,
    dish_demo: &'a Image,
    cover_pal: palette::CoverPalette,
}

/// Render every showcase screen at the current offscreen size (`screen` = physical px).
pub(super) fn render_showcase(
    window: &MinimalSoftwareWindow,
    w: &MainWindow,
    out_dir: &Path,
    screen: (u32, u32),
) -> Result<()> {
    let cover_bytes = synthetic_cover_bytes();
    let (cover_buf, mini_cover_buf, cover_pal) =
        decode_cover_pair(&cover_bytes).context("decode synthetic cover")?;
    let cover_img = Image::from_rgba8_premultiplied(cover_buf);
    let mini_cover_img = Image::from_rgba8_premultiplied(mini_cover_buf);
    let (cover_demo, mini_demo) = (cover_img.clone(), mini_cover_img.clone());

    let dish_bytes = synthetic_dish_photo_bytes();
    let dish_buf = decode_recipe_photo(&dish_bytes).context("decode synthetic dish photo")?;
    let dish_img = Image::from_rgba8_premultiplied(dish_buf);
    let dish_demo = dish_img.clone();
    let ctx = ShotCtx {
        window,
        w,
        out_dir,
        screen,
        cover_img: &cover_img,
        mini_cover_img: &mini_cover_img,
        dish_img: &dish_img,
        cover_demo: &cover_demo,
        mini_demo: &mini_demo,
        dish_demo: &dish_demo,
        cover_pal,
    };
    basic::shoot_core_screens(&ctx)?;
    home::shoot_home_screens(&ctx)?;
    photo_frame::shoot_photo_screens(&ctx)?;
    meetings::shoot_meeting_screens(&ctx)?;
    hardware::shoot_hardware_screens(&ctx)?;

    render_slides(window, w, out_dir, screen, &mini_demo)?;
    render_daily(
        window,
        w,
        out_dir,
        screen,
        &mini_demo,
        &cover_demo,
        cover_pal,
    )?;
    tools_demo::render_tools(window, w, out_dir)?;
    tools_demo::render_school(window, w, out_dir)
}
