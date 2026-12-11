//! Screenshot scenes for the daily helper views and the carousel slides.

use super::*;

/// The daily helper views (51..58): QR drop, guest Wi-Fi, clipboard, call sign,
/// quick card, sunrise, listen-in badge and the PC chat panel.
pub(super) fn render_daily(
    window: &MinimalSoftwareWindow,
    w: &MainWindow,
    out_dir: &Path,
    screen: (u32, u32),
    mini_cover: &Image,
    cover: &Image,
    cover_pal: palette::CoverPalette,
) -> Result<()> {
    use slint::platform::{PointerEventButton, WindowEvent};
    let shot = |name: &str| render_to_png(window, &out_dir.join(name));
    let p = w.global::<Pack>();
    let logical_w = screen.0 as f32 / pack::scale_for(screen.1);
    let tap = |x: f32, y: f32| {
        let pos = slint::LogicalPosition::new(x, y);
        let win = w.window();
        win.dispatch_event(WindowEvent::PointerPressed {
            position: pos,
            button: PointerEventButton::Left,
        });
        win.dispatch_event(WindowEvent::PointerReleased {
            position: pos,
            button: PointerEventButton::Left,
        });
        win.dispatch_event(WindowEvent::PointerExited);
    };
    let mut d = daily::DailyUi::default();
    let demo_player = |on: bool| {
        w.set_has_track(on);
        w.set_player_expanded(false);
        w.set_playing(true);
        w.set_track_title("Midnight City".into());
        w.set_track_artist("M83".into());
        w.set_mini_cover_image(mini_cover.clone());
        w.set_has_cover_image(true);
        w.set_track_progress(0.42);
    };

    // QR drop (link), long text, guest Wi-Fi
    reset_window_defaults(w);
    show_demo_qr_drop(w, &mut d, DEMO_QR_LINK);
    shot("51_qr_drop.png")?;
    show_demo_qr_drop(w, &mut d, "Meeting notes: the quarterly planning moves to Thursday 14:30 in room B2, bring the updated budget sheet and the printed roadmap for the review.");
    shot("51b_qr_drop_long_text.png")?;
    d.show_guest_wifi(w, "HomePod Guest", "welcome-2026", "");
    p.set_qr_image(synthetic_qr_image());
    p.set_qr_has_image(true);
    shot("51c_guest_wifi.png")?;
    d.show_guest_wifi(
        w,
        "The Very Long Guest Network Name 5G",
        "correct-horse-battery-staple-2026",
        "",
    );
    p.set_qr_has_image(false);
    shot("51d_guest_wifi_no_qr_long.png")?;
    d.close_qr(w);

    // Clipboard history, action sheet, empty
    reset_window_defaults(w);
    let mut clip = demo_clipboard();
    clip.extend(demo_clipboard());
    d.apply_clipboard(w, &clip);
    p.set_clip_open(true);
    shot("52_clipboard.png")?;
    tap(logical_w * 0.25, 70.0);
    shot("52b_clipboard_actions.png")?;
    p.set_clip_open(false);
    d.apply_clipboard(w, &[]);
    p.set_clip_open(true);
    shot("52c_clipboard_empty.png")?;
    p.set_clip_open(false);

    // On a call: plain, with the mini player bar, recording, full player open, night
    reset_window_defaults(w);
    d.set_in_call(w, true);
    shot("53_call_sign.png")?;
    demo_player(true);
    shot("53b_call_sign_player_bar.png")?;
    pack::apply_meeting_state(w, true, false, 95);
    shot("53c_call_sign_recording.png")?;
    pack::apply_meeting_state(w, false, false, 0);
    w.set_night_mode(true);
    shot("53d_call_sign_night.png")?;
    w.set_night_mode(false);
    show_demo_player(w, cover, cover_pal);
    shot("53e_call_pill_full_player.png")?;
    d.set_in_call(w, false);

    // Quick card
    reset_window_defaults(w);
    apply_demo_home_data(w);
    d.show_quick_card(w, "Conversion", &demo_quick_card_lines());
    shot("54_quick_card.png")?;
    d.show_quick_card(w, "Time in Tokyo", &["22:42".to_string()]);
    shot("54b_quick_card_one_line.png")?;
    d.close_quick_card(w);

    // Sunrise glow behind the clock (early and nearly full)
    reset_window_defaults(w);
    apply_demo_home_data(w);
    w.set_sunrise_progress(0.3);
    d.apply_sunrise(w, 0.35, [255, 150, 60]);
    shot("55_sunrise_early.png")?;
    w.set_sunrise_progress(1.0);
    d.apply_sunrise(w, 1.0, [255, 205, 120]);
    shot("55b_sunrise_full.png")?;
    w.set_sunrise_progress(0.0);

    // Listen-in badge: on the clock, over a banner and over the call sign
    reset_window_defaults(w);
    apply_demo_home_data(w);
    d.set_listen_in(w, true);
    shot("56_listen_in.png")?;
    p.set_meeting_banner_title("Weekly planning".into());
    p.set_meeting_banner(true);
    shot("56b_listen_in_banner.png")?;
    p.set_meeting_banner(false);
    d.set_in_call(w, true);
    shot("56c_listen_in_call.png")?;
    d.set_in_call(w, false);
    d.set_listen_in(w, false);

    // PC chat: panel, and the entry buttons on the PC / notification slides
    reset_window_defaults(w);
    for (text, out) in demo_chat() {
        d.add_chat(w, text, out, "14:07");
    }
    p.set_chat_open(true);
    shot("57_chat.png")?;
    p.set_chat_open(false);
    p.set_chat(ModelRc::default());
    p.set_chat_open(true);
    shot("57b_chat_empty.png")?;
    p.set_chat_open(false);
    reset_window_defaults(w);
    apply_demo_home_data(w);
    let mut sui = slides::SlidesUi::default();
    slides::apply_demo(w, &mut sui);
    p.set_slide(slides::SLIDE_PC);
    shot("58_pc_slide_chat_button.png")?;
    p.set_slide(slides::SLIDE_NOTIFICATIONS);
    shot("58b_notifications_clipboard_button.png")?;
    p.set_notes(ModelRc::default());
    shot("58c_notifications_empty_clipboard_button.png")?;
    reset_window_defaults(w);
    Ok(())
}

/// The top-level carousel slides (40..46) with demo data, plus the states behind a tap.
pub(super) fn render_slides(
    window: &MinimalSoftwareWindow,
    w: &MainWindow,
    out_dir: &Path,
    screen: (u32, u32),
    mini_cover: &Image,
) -> Result<()> {
    use slint::platform::{PointerEventButton, WindowEvent};
    let shot = |name: &str| render_to_png(window, &out_dir.join(name));
    let p = w.global::<Pack>();
    let logical_w = screen.0 as f32 / pack::scale_for(screen.1);
    let tap = |x: f32, y: f32| {
        let pos = slint::LogicalPosition::new(x, y);
        let win = w.window();
        win.dispatch_event(WindowEvent::PointerPressed {
            position: pos,
            button: PointerEventButton::Left,
        });
        win.dispatch_event(WindowEvent::PointerReleased {
            position: pos,
            button: PointerEventButton::Left,
        });
        win.dispatch_event(WindowEvent::PointerExited);
    };

    reset_window_defaults(w);
    apply_demo_home_data(w);
    let mut sui = slides::SlidesUi::default();
    slides::apply_demo(w, &mut sui);
    slides::apply_demo_weather(w, 2, false);
    w.set_weather_city("Prague".into());

    // Home slide: clock, glance line (next event, parcel) and the playback bar
    w.set_has_track(true);
    w.set_player_expanded(false);
    w.set_playing(true);
    w.set_track_title("Midnight City".into());
    w.set_track_artist("M83".into());
    w.set_mini_cover_image(mini_cover.clone());
    w.set_has_cover_image(true);
    w.set_track_progress(0.42);
    shot("40_slide_home.png")?;
    w.set_has_track(false);
    shot("40b_slide_home_no_player.png")?;

    p.set_slide(slides::SLIDE_PC);
    shot("41_slide_pc.png")?;
    let now = demo_now();
    sui.on_telemetry(w, None, None, 0, 0, 0, 0, false, now);
    shot("41b_slide_pc_offline.png")?;
    slides::apply_demo(w, &mut sui);

    p.set_slide(slides::SLIDE_NOTIFICATIONS);
    shot("42_slide_notifications.png")?;
    slides::apply_notes(w, &[], now);
    shot("42b_slide_notifications_empty.png")?;

    p.set_slide(slides::SLIDE_WEATHER);
    for (name, scene, night) in [
        ("43_weather_rain.png", 5, false),
        ("43b_weather_clear_night.png", 1, true),
        ("43c_weather_snow.png", 6, false),
        ("43d_weather_clear_day.png", 0, false),
        ("43e_weather_fog.png", 4, false),
        ("43f_weather_storm_night.png", 7, true),
        ("43g_weather_partly_cloudy.png", 2, false),
        ("43h_weather_overcast.png", 3, false),
    ] {
        slides::apply_demo_weather(w, scene, night);
        shot(name)?;
    }
    w.set_night_mode(true);
    slides::apply_demo_weather(w, 5, true);
    shot("43i_weather_rain_night_mode.png")?;
    w.set_night_mode(false);
    // The last fetch failed: the numbers are from an earlier one.
    slides::apply_demo_weather(w, 6, false);
    p.set_wx_note("Offline · from 06:00".into());
    shot("43j_weather_snow_offline.png")?;

    // Cheat sheets and markets: tools opened from the Tools / Info slide.
    p.set_slide(slides::SLIDE_TOOLS);
    shot("47_slide_tools.png")?;
    let tl = w.global::<Tools>();
    let show_tool = |id: &str| {
        tl.set_tool("".into());
        tl.set_tool(id.into());
        tl.set_open(!id.is_empty());
    };
    show_tool("cheats");
    shot("44_cheatsheet_pinout.png")?;
    slides::apply_sheet_view(w, &slides::demo_sheet_view("desktop-mode-keys.md"));
    shot("44b_cheatsheet_keys.png")?;
    slides::apply_sheet_view(
        w,
        &crate::services::slides::CheatsheetView {
            name: "breadboard-wiring.png".into(),
            title: "breadboard wiring".into(),
            kind: "image".into(),
            ..Default::default()
        },
    );
    slides::apply_sheet_image(w, Some(slides::demo_sheet_image()));
    shot("44c_cheatsheet_image.png")?;
    slides::apply_sheets(w, &[]);
    slides::clear_sheet(w);
    shot("44d_cheatsheets_empty.png")?;
    show_tool("");

    p.set_slide(slides::SLIDE_DECK);
    shot("45_deck.png")?;
    // Restart PC (3rd tile): asks first
    let tile_w = (logical_w - 28.0 - 3.0 * 8.0) / 4.0;
    tap(14.0 + 2.0 * (tile_w + 8.0) + tile_w / 2.0, 110.0);
    shot("45b_deck_restart_confirm.png")?;

    p.set_slide(slides::SLIDE_TOOLS);
    show_tool("markets");
    shot("46_markets.png")?;
    // Tap a watchlist row: remove confirm
    let list_x = 14.0 + (176.0f32).min(logical_w * 0.33) + 8.0;
    tap(list_x + 40.0, 54.0 + 60.0);
    shot("46c_markets_remove_confirm.png")?;
    show_tool("markets");
    // "Add": the mini keyboard with a ticker typed
    tap(logical_w - 16.0 - 22.0, 29.0);
    for k in ["T", "S", "L", "A"] {
        sui.ticker_key(w, k);
    }
    shot("46b_markets_keyboard.png")?;
    tap(logical_w - 120.0, 30.0); // Cancel
    let mut stale = slides::demo_markets(demo_now() - chrono::Duration::minutes(40));
    stale.stale = true;
    slides::apply_markets(w, &stale, demo_now());
    show_tool("markets");
    shot("46d_markets_offline.png")?;
    sui.ticker_key(w, "clear");
    show_tool("");
    p.set_slide(0);
    Ok(())
}
