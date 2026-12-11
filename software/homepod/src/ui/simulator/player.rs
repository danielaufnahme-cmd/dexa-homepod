//! Simulator callbacks for the player, the clock format and night mode.

use super::apply::apply_track;
use super::state::SharedSim;
use super::*;

/// Night mode, expand/minimize and the transport buttons.
pub(super) fn wire_player(win: &MainWindow, sim: &SharedSim) {
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_toggle_night_mode(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut s = sim.borrow_mut();
            s.night_mode = !s.night_mode;
            w.set_night_mode(s.night_mode);
            apply_track(&w, &s);
        });
    }
    {
        let weak = win.as_weak();
        win.on_expand_player(move || {
            if let Some(w) = weak.upgrade() {
                w.set_player_expanded(true);
            }
        });
    }
    {
        let weak = win.as_weak();
        win.on_minimize_player(move || {
            if let Some(w) = weak.upgrade() {
                w.set_player_expanded(false);
            }
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_toggle_play(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut s = sim.borrow_mut();
            s.playing = !s.playing;
            apply_track(&w, &s);
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_next_track(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut s = sim.borrow_mut();
            s.track_idx = (s.track_idx + 1) % s.tracks.len();
            s.pos_s = 0.0;
            s.playing = true;
            apply_track(&w, &s);
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_prev_track(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut s = sim.borrow_mut();
            s.track_idx = if s.track_idx == 0 {
                s.tracks.len() - 1
            } else {
                s.track_idx - 1
            };
            s.pos_s = 0.0;
            s.playing = true;
            apply_track(&w, &s);
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_seek_to(move |frac| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = sim.borrow_mut();
            let dur = s.tracks[s.track_idx].dur_s;
            s.pos_s = frac.clamp(0.0, 1.0) as f64 * dur;
            apply_track(&w, &s);
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_toggle_24h(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut s = sim.borrow_mut();
            s.use_24h = !s.use_24h;
            w.set_setting_24h(s.use_24h);
            let (t, a, d) = format_clock(Local::now(), s.use_24h);
            w.set_clock_time(t.into());
            w.set_clock_ampm(a.into());
            w.set_clock_date(d.into());
        });
    }
}
