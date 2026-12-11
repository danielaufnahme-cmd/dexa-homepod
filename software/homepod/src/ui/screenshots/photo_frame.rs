//! Showcase screens for the photo frame, mirror, health banner, touch test, photo preview and sunrise glow.

use super::ShotCtx;
use super::*;

/// Renders the photo frame, mirror and related overlays.
pub(super) fn shoot_photo_screens(ctx: &ShotCtx) -> Result<()> {
    let (window, w, out_dir) = (ctx.window, ctx.w, ctx.out_dir);
    let (pw, ph) = ctx.screen;
    let (cover_demo, dish_demo, cover_pal) = (ctx.cover_demo, ctx.dish_demo, ctx.cover_pal);
    let p = w.global::<Pack>();
    let shot = |name: &str| render_to_png(window, &out_dir.join(name));
    // #8 Photo frame slideshow and #12 mirror (bundled wallpapers stand in for photos / camera)
    let photos = demo_photo_paths();
    let photo = |idx: usize, mirror: bool| {
        photos
            .get(idx % photos.len().max(1))
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| pack::decode_cover_crop(&bytes, pw, ph, mirror))
            .map(Image::from_rgb8)
    };
    reset_window_defaults(w);
    if let Some(img) = photo(7, false) {
        p.set_slide_a(img);
        p.set_slideshow_active(true);
        shot("24_slideshow.png")?;
        p.set_slideshow_active(false);
        p.set_slide_a(Image::default());
    } else {
        tracing::warn!("no demo photos found: skipping 24_slideshow.png");
    }
    reset_window_defaults(w);
    p.set_mirror_on(true);
    shot("25b_mirror_starting.png")?;
    if let Some(img) = photo(1, true) {
        p.set_mirror_frame(img);
        p.set_mirror_has_frame(true);
        shot("25_mirror.png")?;
        p.set_mirror_frame(Image::default());
    }

    // #13 Health coach banner (home and over the player, where it must not cover the buttons)
    reset_window_defaults(w);
    p.set_nudge_text(
        "You have been sitting for an hour. Time for a short stretch and a glass of water.".into(),
    );
    shot("26_health_banner.png")?;
    show_demo_player(w, cover_demo, cover_pal);
    p.set_nudge_text("Time for a glass of water.".into());
    shot("26b_health_banner_player.png")?;

    // #25 Touch test (two targets hit, a few tap markers)
    reset_window_defaults(w);
    p.set_touch_test(true);
    p.set_touch_step(2);
    p.set_touch_marks(ModelRc::new(VecModel::from(vec![
        TouchMark { x: 0.085, y: 0.13 },
        TouchMark { x: 0.91, y: 0.115 },
        TouchMark { x: 0.62, y: 0.71 },
    ])));
    p.set_touch_last("Last tap  x 0.620  ·  y 0.710  ·  missed the target".into());
    shot("30_touch_test.png")?;

    // #11 Photo preview with the Scan button
    reset_window_defaults(w);
    w.set_photo_preview_image(dish_demo.clone());
    w.set_photo_preview_has_image(true);
    w.set_photo_preview_open(true);
    shot("31_photo_preview_scan.png")?;

    // #4 Sunrise glow before an alarm (early and nearly full)
    reset_window_defaults(w);
    w.set_clock_time("06:48".into());
    w.set_sunrise_progress(0.35);
    shot("32_sunrise_early.png")?;
    w.set_sunrise_progress(0.95);
    shot("32b_sunrise_full.png")?;
    Ok(())
}
