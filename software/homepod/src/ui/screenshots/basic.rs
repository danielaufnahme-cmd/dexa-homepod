//! Showcase screens 00 to 10: start screen, clock, settings, player, timers, alarm, recipe, captions and toast.

use super::ShotCtx;
use super::*;

/// Renders the basic screens of the device.
pub(super) fn shoot_core_screens(ctx: &ShotCtx) -> Result<()> {
    let (window, w, out_dir) = (ctx.window, ctx.w, ctx.out_dir);
    let (cover_img, mini_cover_img, dish_img) = (ctx.cover_img, ctx.mini_cover_img, ctx.dish_img);
    let (pw, ph) = ctx.screen;
    let cover_pal = ctx.cover_pal;
    // 0. 00_start_screen.png (the wordmark until the home slide has real data)
    reset_window_defaults(w);
    w.global::<Pack>().set_booting(true);
    render_to_png(window, &out_dir.join("00_start_screen.png"))?;
    w.global::<Pack>().set_booting(false);

    // 1. 01_clock_day.png (clean airy clock + weather)
    reset_window_defaults(w);
    render_to_png(window, &out_dir.join("01_clock_day.png"))?;

    // 1b. 01b_settings.png (opened from top-right gear button)
    reset_window_defaults(w);
    w.set_settings_open(true);
    render_to_png(window, &out_dir.join("01b_settings.png"))?;

    // 1d. 01d_clock_custom_wallpaper.png (a preset picked in the web panel)
    reset_window_defaults(w);
    let preset = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets/wallpapers/nepal-himalaya-peaks-photo.jpg");
    if let Some(buf) = std::fs::read(preset)
        .ok()
        .and_then(|b| decode_wallpaper(&b, pw, ph))
    {
        w.set_custom_wallpaper(Image::from_rgb8(buf));
        w.set_has_custom_wallpaper(true);
        render_to_png(window, &out_dir.join("01d_clock_custom_wallpaper.png"))?;
        w.set_has_custom_wallpaper(false);
    }

    // 1c. 01c_settings_face_id.png (Face ID & Camera tab)
    reset_window_defaults(w);
    w.set_settings_open(true);
    w.set_settings_tab(SETTINGS_TAB_CAMERA);
    w.set_vision_owner_only(true);
    w.set_vision_users_count(2);
    render_to_png(window, &out_dir.join("01c_settings_face_id.png"))?;

    // 2. 02_clock_night.png
    reset_window_defaults(w);
    w.set_night_mode(true);
    w.set_clock_time("23:15".into());
    w.set_weather_temp("9°C".into());
    w.set_weather_cond("Clear".into());
    w.set_weather_hilo("H 14° · L 6°".into());
    w.set_weather_icon(1);
    render_to_png(window, &out_dir.join("02_clock_night.png"))?;

    // 3. 03_clock_mini_player.png
    reset_window_defaults(w);
    let pal = palette::build_player_palette(Some(cover_pal), false);
    w.set_has_track(true);
    w.set_player_expanded(false);
    w.set_playing(true);
    w.set_track_title("Midnight City".into());
    w.set_track_artist("M83".into());
    w.set_track_album("Hurry Up, We're Dreaming".into());
    w.set_cover_image(cover_img.clone());
    w.set_mini_cover_image(mini_cover_img.clone());
    w.set_has_cover_image(true);
    w.set_track_progress(0.42);
    w.set_player_accent(pal.accent.to_slint());
    render_to_png(window, &out_dir.join("03_clock_mini_player.png"))?;

    // 4a. 04_player_cover.png (centered 142x142 cover + seek bar + transport controls)
    reset_window_defaults(w);
    w.set_has_track(true);
    w.set_player_expanded(true);
    w.set_playing(true);
    w.set_track_title("Midnight City".into());
    w.set_track_artist("M83".into());
    w.set_track_album("Hurry Up, We're Dreaming".into());
    w.set_cover_image(cover_img.clone());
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
    render_to_png(window, &out_dir.join("04_player_cover.png"))?;

    // 5. 05_timer_countdown.png (Multi-timer: Pasta + Sauce)
    reset_window_defaults(w);
    w.set_timers_count(2);
    w.set_timer_label("Pasta".into());
    w.set_timer_remaining("04:32".into());
    w.set_timer_progress(0.62);
    w.set_second_timer_label("Sauce".into());
    w.set_second_timer_remaining("11:15".into());
    render_to_png(window, &out_dir.join("05_timer_countdown.png"))?;

    // 6. 06_alarm_ringing.png
    reset_window_defaults(w);
    w.set_clock_time("07:00".into());
    w.set_ringing_active(true);
    w.set_ringing_kind("ALARM".into());
    w.set_ringing_label("Morning Wake-up".into());
    render_to_png(window, &out_dir.join("06_alarm_ringing.png"))?;

    let sample_ingredients: Vec<SharedString> = [
        "2 salmon fillets (180 g each)",
        "2 tbsp unsalted butter",
        "3 cloves garlic, minced",
        "1 tsp fresh thyme leaves",
        "1 lemon, zested & halved",
        "1 tbsp extra-virgin olive oil",
        "Flaky sea salt & black pepper",
    ]
    .into_iter()
    .map(SharedString::from)
    .collect();

    // 7a. 07_recipe_view.png
    reset_window_defaults(w);
    w.set_recipe_visible(true);
    w.set_recipe_title("Garlic Butter Salmon".into());
    w.set_recipe_servings("2 serv".into());
    w.set_recipe_total_time("25 min".into());
    w.set_recipe_step(1);
    w.set_recipe_total_steps(5);
    w.set_recipe_step_text(
        "Sear the salmon fillets skin-side down in olive oil for 4 minutes until crisp, then baste with melted garlic butter, lemon zest, and fresh thyme."
            .into(),
    );
    w.set_recipe_step_timer("04:00 timer".into());
    w.set_recipe_active_timer("03:48".into());
    w.set_recipe_has_photo(true);
    w.set_recipe_photo(dish_img.clone());
    w.set_recipe_ingredients(ModelRc::new(VecModel::from(sample_ingredients.clone())));
    render_to_png(window, &out_dir.join("07_recipe_view.png"))?;

    // 7b. 07b_recipe_ingredients.png
    reset_window_defaults(w);
    w.set_recipe_visible(true);
    w.set_recipe_title("Garlic Butter Salmon".into());
    w.set_recipe_servings("2 serv".into());
    w.set_recipe_total_time("25 min".into());
    w.set_recipe_step(1);
    w.set_recipe_total_steps(5);
    w.set_recipe_step_text(
        "Sear the salmon fillets skin-side down in olive oil for 4 minutes until crisp, then baste with melted garlic butter, lemon zest, and fresh thyme."
            .into(),
    );
    w.set_recipe_step_timer("04:00 timer".into());
    w.set_recipe_active_timer("03:48".into());
    w.set_recipe_has_photo(true);
    w.set_recipe_photo(dish_img.clone());
    w.set_recipe_ingredients(ModelRc::new(VecModel::from(sample_ingredients)));
    w.set_recipe_ingredients_open(true);
    w.set_recipe_scale_factor(1.0);
    render_to_png(window, &out_dir.join("07b_recipe_ingredients.png"))?;

    // 8. 08_voice_listening_speaking.png
    reset_window_defaults(w);
    w.set_voice_state(3);
    w.set_voice_heard_text("What's the weather like today?".into());
    w.set_voice_answer_text(
        "It's 14 degrees and partly cloudy in Prague, with a high of 16.".into(),
    );
    render_to_png(window, &out_dir.join("08_voice_listening_speaking.png"))?;

    // 9. 09_translator_captions.png
    reset_window_defaults(w);
    w.set_caption_visible(true);
    w.set_caption_original("Kde je nejbližší vlakové nádraží?".into());
    w.set_caption_translated("Where is the nearest train station?".into());
    render_to_png(window, &out_dir.join("09_translator_captions.png"))?;

    // 10. 10_screen_mode_toast.png
    reset_window_defaults(w);
    w.set_toast_visible(true);
    w.set_toast_text("Screen: always on".into());
    render_to_png(window, &out_dir.join("10_screen_mode_toast.png"))?;
    Ok(())
}
