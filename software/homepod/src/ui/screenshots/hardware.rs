//! Showcase screens of the Pi 5 hardware layer and the alarm / Do Not Disturb states: knob HUD, status lane, carry profile, next alarm.

use super::ShotCtx;
use super::*;

/// Renders the knob HUD, status lane, carry profile and alarm screens.
pub(super) fn shoot_hardware_screens(ctx: &ShotCtx) -> Result<()> {
    let (window, w, out_dir) = (ctx.window, ctx.w, ctx.out_dir);
    let mini_demo = ctx.mini_demo;
    let p = w.global::<Pack>();
    let shot = |name: &str| render_to_png(window, &out_dir.join(name));
    // ---- Pi 5 hardware layer: knob HUD pill, distance-aware clock, travel switch, radar on the stats card ----
    reset_window_defaults(w);
    p.set_hud_text("Volume 58%".into());
    p.set_hud_visible(true);
    shot("37_knob_hud_volume.png")?;
    p.set_hud_text("Knob: Scroll".into());
    shot("37b_knob_hud_mode.png")?;
    // Status lane: the HUD and a toast side by side, under the Listening badge
    p.set_hud_text("Volume 58%".into());
    p.set_listen_in(true);
    w.set_toast_text("Screen: always on".into());
    w.set_toast_visible(true);
    shot("37e_status_lane_hud_toast.png")?;
    w.set_toast_visible(false);
    p.set_listen_in(false);
    p.set_hud_visible(false);
    p.set_glance_mode(true);
    shot("37c_clock_glance_mode.png")?;
    p.set_glance_mode(false);
    w.set_settings_open(true);
    w.set_settings_tab(SETTINGS_TAB_GENERAL);
    // Settings: the default Carry profile (it replaced the Travel Mode chip; Travel Mode is in the Carry panel).
    p.set_carry_profile("carry".into());
    shot("37d_settings_default_carry_profile.png")?;
    w.set_night_mode(true);
    shot("37d_settings_default_carry_profile_night.png")?;
    w.set_night_mode(false);
    p.set_carry_profile("school".into());
    w.set_settings_open(false);

    // ---- Alarms on screen, knob quick timer, Do Not Disturb ----
    reset_window_defaults(w);
    p.set_next_alarm("06:45".into());
    shot("38_clock_next_alarm.png")?;
    w.set_night_mode(true);
    shot("38b_clock_next_alarm_night.png")?;
    w.set_night_mode(false);
    w.set_has_track(true);
    w.set_track_title("Midnight City".into());
    w.set_track_artist("M83".into());
    w.set_mini_cover_image(mini_demo.clone());
    w.set_has_cover_image(true);
    w.set_track_progress(0.42);
    shot("38c_clock_next_alarm_mini_player.png")?;
    w.set_has_track(false);
    p.set_dnd(true);
    shot("38d_clock_dnd_next_alarm.png")?;
    w.set_night_mode(true);
    p.set_next_alarm("6:45 AM".into());
    shot("38e_clock_dnd_night_12h.png")?;
    w.set_night_mode(false);
    p.set_next_alarm("06:45".into());
    // Every pill at once: the row must still clear the night and gear buttons.
    pack::apply_power(w, &demo_power());
    w.set_offline(true);
    w.set_muted(true);
    w.set_bt_device("AirPods Pro".into());
    shot("38f_clock_dnd_alarm_crowded.png")?;
    w.set_offline(false);
    w.set_muted(false);
    w.set_bt_device("".into());
    reset_window_defaults(w);
    p.set_hud_text("Timer 12 min · click to start".into());
    p.set_hud_visible(true);
    shot("38g_knob_hud_timer.png")?;
    p.set_hud_visible(false);
    w.set_settings_open(true);
    w.set_settings_tab(SETTINGS_TAB_SOUND);
    p.set_dnd(true);
    p.set_sleep_minutes(30);
    p.set_sleep_sound("rain".into());
    shot("38h_settings_modes_dnd_sleep_timer.png")?;
    w.set_night_mode(true);
    shot("38i_settings_modes_night.png")?;
    w.set_settings_open(false);
    reset_window_defaults(w);
    Ok(())
}
