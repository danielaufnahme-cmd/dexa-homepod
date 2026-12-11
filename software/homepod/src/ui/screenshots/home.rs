//! Showcase screens for clock faces, home cards, the study overlay, power read-outs, Wi-Fi setup and the settings pages.

use super::ShotCtx;
use super::*;

/// Renders the clock faces, home cards and settings pages.
pub(super) fn shoot_home_screens(ctx: &ShotCtx) -> Result<()> {
    let (window, w, out_dir) = (ctx.window, ctx.w, ctx.out_dir);
    let cover_demo = ctx.cover_demo;
    let mini_demo = ctx.mini_demo;
    let p = w.global::<Pack>();
    let shot = |name: &str| render_to_png(window, &out_dir.join(name));
    // #7 Clock faces (modern is 01_clock_day)
    {
        let (name, face) = ("12_face_analog.png", "analog");
        reset_window_defaults(w);
        p.set_clock_face(face.into());
        p.set_clock_h(10);
        p.set_clock_m(9);
        p.set_clock_s(36);
        w.set_clock_time("10:09".into());
        pack::apply_power(w, &demo_power());
        shot(name)?;
    }
    // Faces with the mini player bar (least room) and in night mode
    reset_window_defaults(w);
    p.set_clock_face("analog".into());
    w.set_has_track(true);
    w.set_track_title("Midnight City".into());
    w.set_track_artist("M83".into());
    w.set_mini_cover_image(mini_demo.clone());
    w.set_has_cover_image(true);
    w.set_track_progress(0.42);
    shot("12b_face_analog_mini_player.png")?;

    // #9 Home cards
    reset_window_defaults(w);
    apply_demo_home_data(w);
    w.set_has_track(true);
    w.set_playing(true);
    w.set_track_title("Midnight City".into());
    w.set_track_artist("M83".into());
    w.set_track_album("Hurry Up, We're Dreaming".into());
    w.set_cover_image(cover_demo.clone());
    w.set_mini_cover_image(mini_demo.clone());
    w.set_has_cover_image(true);
    w.set_track_progress(0.42);
    p.set_home_page(2);
    shot("15_card_now_playing.png")?;
    pack::apply_packages(w, &demo_packages());
    pack::apply_trips(w, &demo_trips(), demo_now());
    p.set_home_page(1);
    shot("16_card_today.png")?;
    w.set_has_track(false);
    shot("16c_card_today_no_player.png")?;
    // System Info is a tool of the Tools / Info slide.
    let tl = w.global::<Tools>();
    tl.set_tool("stats".into());
    tl.set_open(true);
    shot("18_tool_stats.png")?;
    tl.set_open(false);
    tl.set_tool("".into());

    // Empty states: nothing playing, an empty day, no battery sensor
    reset_window_defaults(w);
    p.set_home_page(2);
    shot("15b_card_now_playing_empty.png")?;
    p.set_home_page(1);
    shot("16b_card_today_empty.png")?;
    pack::apply_system_stats(w, &demo_stats());
    tl.set_tool("stats".into());
    tl.set_open(true);
    shot("18b_tool_stats_no_battery.png")?;
    tl.set_open(false);
    tl.set_tool("".into());

    // Flashcard quiz overlay
    reset_window_defaults(w);
    let mut card = demo_study_cards().remove(0);
    pack::apply_study(w, Some(&card));
    shot("21_study_question.png")?;
    card.revealed = true;
    card.grade = "partial".into();
    card.feedback = "Close. Say it in your own words next time.".into();
    pack::apply_study(w, Some(&card));
    shot("22_study_answer.png")?;
    pack::apply_study(w, None);

    // #5 Power readout + the status row (worst case: every pill at once)
    reset_window_defaults(w);
    pack::apply_power(w, &demo_power());
    shot("19_power_readout.png")?;
    w.set_muted(true);
    w.set_offline(true);
    w.set_bt_device("AirPods Pro".into());
    shot("19b_status_row_crowded.png")?;
    // Timer countdown keeps a compact clock next to the pills
    reset_window_defaults(w);
    pack::apply_power(
        w,
        &PowerInfo {
            charging: true,
            runtime_min: None,
            ..demo_power()
        },
    );
    w.set_timers_count(1);
    w.set_timer_label("Pasta".into());
    w.set_timer_remaining("04:32".into());
    w.set_timer_progress(0.62);
    shot("19c_timer_with_power.png")?;

    // #1 Wi-Fi setup card
    reset_window_defaults(w);
    pack::apply_wifi(w, &demo_wifi());
    p.set_wifi_qr(synthetic_qr_image());
    p.set_wifi_has_qr(true);
    shot("20_wifi_setup.png")?;
    p.set_wifi_has_qr(false);
    shot("20b_wifi_setup_no_qr.png")?;

    // Settings pages: Display (#7 #8 #6 #12), Modes (#4 #17 #18 #13 #22), Demo views
    reset_window_defaults(w);
    w.set_settings_open(true);
    w.set_settings_tab(SETTINGS_TAB_DISPLAY);
    p.set_clock_face("analog".into());
    p.set_slideshow(true);
    shot("21_settings_display.png")?;
    reset_window_defaults(w);
    w.set_settings_open(true);
    w.set_settings_tab(SETTINGS_TAB_SOUND);
    p.set_sleep_sound("brown_noise".into());
    shot("22_settings_modes.png")?;
    reset_window_defaults(w);
    w.set_settings_open(true);
    w.set_simulator_mode(true);
    w.set_settings_tab(SETTINGS_TAB_DEMO);
    shot("22b_settings_demo_views.png")?;
    Ok(())
}
