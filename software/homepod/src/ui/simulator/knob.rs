//! Simulator stand-in for the rotary knob: the quick timer in Timer mode, or the alarm time editor while it is open.

use super::apply::trigger_toast;
use super::state::SharedSim;
use super::*;

/// Registers `on_sim_knob`.
pub(super) fn wire_knob(win: &MainWindow, sim: &SharedSim) {
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        let quick = Rc::new(RefCell::new(crate::knob::QuickTimer::default()));
        win.on_sim_knob(move |steps| {
            let Some(w) = weak.upgrade() else { return };
            let t = w.global::<Tools>();
            if t.get_open() && t.get_tool() == "alarms" && t.get_al_edit_open() {
                if steps == 0 {
                    t.invoke_al_save()
                } else {
                    t.invoke_al_step(steps)
                }
                return;
            }
            let now = Instant::now();
            let ctx = crate::knob::KnobCtx {
                mode: crate::knob::KnobMode::Timer,
                quick_min: quick.borrow().current(now),
                ringing: w.get_ringing_active(),
                ..Default::default()
            };
            let p = w.global::<Pack>();
            if steps != 0 {
                let r = crate::knob::rotate(&ctx, steps, 4);
                if let Some(m) = r.quick_min {
                    quick.borrow_mut().set(m, now);
                }
                p.set_hud_text(r.hud.into());
                p.set_hud_visible(true);
                let weak2 = w.as_weak();
                let shown = p.get_hud_text();
                slint::Timer::single_shot(Duration::from_millis(1800), move || {
                    if let Some(w) = weak2.upgrade() {
                        if w.global::<Pack>().get_hud_text() == shown {
                            w.global::<Pack>().set_hud_visible(false);
                        }
                    }
                });
                return;
            }
            match crate::knob::resolve_press(crate::knob::KnobPress::Short, &ctx) {
                crate::knob::KnobAction::StartTimer(m) => {
                    quick.borrow_mut().clear();
                    let secs = u64::from(m) * 60;
                    {
                        let mut s = sim.borrow_mut();
                        if s.timer_secs.is_none() {
                            s.timer_secs = Some(secs);
                            s.timer_total = secs;
                            w.set_timers_count(1);
                            w.set_timer_label("".into());
                            w.set_timer_remaining(format_countdown(secs).into());
                            w.set_timer_progress(0.0);
                        } else {
                            s.second_timer_secs = Some(secs);
                            w.set_timers_count(2);
                            w.set_second_timer_label("Timer 2".into());
                            w.set_second_timer_remaining(format_countdown(secs).into());
                        }
                    }
                    p.set_hud_visible(false);
                    trigger_toast(&w, &sim, &format!("Timer {m} min started"));
                }
                crate::knob::KnobAction::DismissRinging => w.set_ringing_active(false),
                _ => trigger_toast(&w, &sim, "Knob click: play / pause"),
            }
        });
    }
}
