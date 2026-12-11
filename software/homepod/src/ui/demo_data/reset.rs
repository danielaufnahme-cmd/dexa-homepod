//! Puts the window and the Pack global back to their defaults before each showcase screen.

use super::*;

pub(in crate::ui) fn reset_window_defaults(w: &MainWindow) {
    w.global::<Pack>().set_booting(false);
    w.set_clock_time("09:42".into());
    w.set_clock_ampm("".into());
    w.set_clock_date("Monday, Dec 7".into());
    w.set_night_mode(false);
    w.set_wallpaper_dim(0.45);
    w.set_screen_off(false);
    w.set_sunrise_progress(0.0);

    w.set_weather_temp("14°C".into());
    w.set_weather_cond("Partly cloudy".into());
    w.set_weather_hilo("H 16° · L 8°".into());
    w.set_weather_city("Prague".into());
    w.set_weather_icon(2);
    w.set_morning_badge("".into());

    w.set_muted(false);
    w.set_offline(false);
    w.set_bt_device("".into());

    w.set_has_track(false);
    w.set_player_expanded(false);
    w.set_playing(false);
    w.set_track_title("".into());
    w.set_track_artist("".into());
    w.set_track_album("".into());
    w.set_has_cover_image(false);
    w.set_cover_image(Image::default());
    w.set_mini_cover_image(Image::default());
    w.set_track_progress(0.0);
    w.set_track_pos_text("0:00".into());
    w.set_track_rem_text("-0:00".into());
    w.set_track_dur_text("0:00".into());

    let def_pal = palette::build_player_palette(None, false);
    w.set_player_bg(def_pal.bg.to_slint());
    w.set_player_surface(def_pal.surface.to_slint());
    w.set_player_accent(def_pal.accent.to_slint());
    w.set_player_text(def_pal.text.to_slint());
    w.set_player_muted_text(def_pal.muted_text.to_slint());

    w.set_timers_count(0);
    w.set_timer_label("".into());
    w.set_timer_remaining("00:00".into());
    w.set_timer_long(false);
    w.set_timer_progress(0.0);
    w.set_second_timer_label("".into());
    w.set_second_timer_remaining("".into());

    w.set_ringing_active(false);
    w.set_ringing_kind("ALARM".into());
    w.set_ringing_label("".into());

    w.set_recipe_visible(false);
    w.set_recipe_title("".into());
    w.set_recipe_servings("".into());
    w.set_recipe_total_time("".into());
    w.set_recipe_step(0);
    w.set_recipe_total_steps(1);
    w.set_recipe_step_text("".into());
    w.set_recipe_step_timer("".into());
    w.set_recipe_active_timer("".into());
    w.set_recipe_ingredients(ModelRc::default());
    w.set_recipe_has_photo(false);
    w.set_recipe_photo(Image::default());
    w.set_recipe_photo_open(false);
    w.set_recipe_ingredients_open(false);
    w.set_recipe_scale_factor(1.0);
    w.set_recipe_saved(false);

    w.set_voice_state(0);
    w.set_voice_heard_text("".into());
    w.set_voice_answer_text("".into());

    w.set_caption_visible(false);
    w.set_caption_original("".into());
    w.set_caption_translated("".into());

    w.set_toast_visible(false);
    w.set_toast_text("".into());
    w.set_settings_open(false);
    w.set_simulator_mode(false);
    w.set_setting_24h(true);
    w.set_setting_auto_night(false);
    w.set_setting_sound_guard(false);
    w.set_setting_display_mode("TouchWake".into());
    w.set_setting_eq_preset("Normal".into());
    w.set_settings_tab(0);
    w.set_vision_enabled(true);
    w.set_vision_owner_only(false);
    w.set_vision_greet(true);
    w.set_vision_auto_dim(true);
    w.set_vision_away(false);
    w.set_vision_users_count(0);
    w.set_photo_preview_open(false);
    w.set_photo_preview_has_image(false);
    w.set_update_modal_open(false);
    reset_pack_defaults(w);
}

/// Defaults of the 24-feature pack views (everything hidden, default preferences).
pub(in crate::ui) fn reset_pack_defaults(w: &MainWindow) {
    {
        let p = w.global::<Pack>();
        p.set_next_alarm("".into());
        p.set_dnd(false);
        p.set_bedtime(false);
        p.set_sleep_minutes(0);
    }
    let p = w.global::<Pack>();
    pack::apply_prefs(w, &UiPrefs::default());
    p.set_home_page(0);
    p.set_clock_h(9);
    p.set_clock_m(42);
    p.set_clock_s(0);
    pack::apply_power(w, &PowerInfo::default());
    p.set_stats_system(ModelRc::default());
    pack::apply_agenda(w, &[], &[]);
    weather::apply_forecast(w, &[]);
    p.set_mirror_on(false);
    p.set_mirror_has_frame(false);
    p.set_wifi_active(false);
    p.set_wifi_has_qr(false);
    p.set_sleep_sound("".into());
    p.set_slideshow_active(false);
    p.set_slide_front_b(false);
    p.set_nudge_text("".into());
    p.set_touch_test(false);
    p.set_touch_step(0);
    p.set_touch_marks(ModelRc::default());
    p.set_touch_last("".into());
    pack::apply_meeting_state(w, false, false, 0);
    p.set_meeting_banner(false);
    p.set_meeting_banner_title("".into());
    p.set_meetings(ModelRc::default());
    p.set_meeting_open(false);
    p.set_meeting_tab(0);
    p.set_meeting_qa(Default::default());
    p.set_meeting_ask_text("".into());
    p.set_meeting_ask_kb(false);
    p.set_meeting_ask_state("".into());
    p.set_meeting_actions(ModelRc::default());
    pack::apply_packages(w, &[]);
    p.set_trips(ModelRc::default());
    pack::apply_study(w, None);
    p.set_qr_open(false);
    p.set_qr_wifi(false);
    p.set_qr_has_image(false);
    p.set_qr_loading(false);
    p.set_clip_open(false);
    p.set_clip_items(ModelRc::default());
    p.set_in_call(false);
    p.set_qcard_open(false);
    p.set_sunrise_color(slint::Color::from_rgb_u8(0xff, 0xbe, 0x55));
    p.set_sunrise_brightness(1.0);
    p.set_listen_in(false);
    p.set_chat_open(false);
    p.set_chat(ModelRc::default());
    p.set_slide(slides::SLIDE_HOME);
}
