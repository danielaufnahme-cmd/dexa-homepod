//! The simulator clock: one tick per second moves the clock, the player, timers, sunrise and the meeting counter.

use super::apply::apply_track;
use super::state::SharedSim;
use super::*;

/// Starts the one-second tick; the caller keeps the returned timer alive.
pub(super) fn start_tick(
    win: &MainWindow,
    sim: &SharedSim,
    pack_state: &Rc<RefCell<pack::PackState>>,
) -> slint::Timer {
    let sim_timer = slint::Timer::default();
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        let sim_pack = pack_state.clone();
        sim_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_secs(1),
            move || {
                let Some(w) = weak.upgrade() else { return };
                let mut s = sim.borrow_mut();
                let now = Local::now();
                let (t, a, d) = format_clock(now, s.use_24h);
                pack::apply_clock_parts(&w, now);
                w.set_clock_time(t.into());
                w.set_clock_ampm(a.into());
                w.set_clock_date(d.into());

                // Pack demos: photo frame, sunrise
                sim_pack.borrow_mut().tick_slideshow(&w, Instant::now());
                if let Some(secs) = s.meeting_secs {
                    s.meeting_secs = Some(secs + 1);
                    pack::apply_meeting_state(&w, true, false, secs + 1);
                }
                if let Some(sp) = s.sunrise {
                    let next = sp + 0.08;
                    s.sunrise = if next >= 1.3 { None } else { Some(next) };
                    w.set_sunrise_progress(if next >= 1.3 { 0.0 } else { next.min(1.0) });
                }

                if s.playing {
                    let dur = s.tracks[s.track_idx].dur_s;
                    s.pos_s += 1.0;
                    if s.pos_s >= dur {
                        s.track_idx = (s.track_idx + 1) % s.tracks.len();
                        s.pos_s = 0.0;
                    }
                    apply_track(&w, &s);
                }

                if let Some(rem) = s.timer_secs {
                    let next_rem = rem.saturating_sub(1);
                    s.timer_secs = if next_rem > 0 { Some(next_rem) } else { None };
                    let txt = format_countdown(next_rem);
                    w.set_timer_remaining(txt.clone().into());
                    w.set_recipe_active_timer(if next_rem > 0 { txt.into() } else { "".into() });
                    let prog = 1.0 - (next_rem as f32 / s.timer_total.max(1) as f32);
                    w.set_timer_progress(prog.clamp(0.0, 1.0));
                    if let Some(r2) = s.second_timer_secs {
                        let nr2 = r2.saturating_sub(1);
                        s.second_timer_secs = if nr2 > 0 { Some(nr2) } else { None };
                        w.set_second_timer_remaining(format_countdown(nr2).into());
                    }
                    if next_rem == 0 {
                        w.set_timers_count(0);
                        w.set_ringing_active(true);
                        w.set_ringing_label("Timer finished".into());
                    }
                }
            },
        );
    }
    sim_timer
}
