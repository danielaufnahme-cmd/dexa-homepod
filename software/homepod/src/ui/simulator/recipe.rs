//! Simulator callbacks for the recipe, photo actions and the ringing alarm.

use super::apply::{apply_recipe, trigger_toast, SIM_STEPS};
use super::state::SharedSim;
use super::*;

/// Photo preview actions.
pub(super) fn wire_photo_actions(win: &MainWindow, sim: &SharedSim) {
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_photo_action(move |act| {
            let Some(w) = weak.upgrade() else { return };
            w.set_photo_preview_open(false);
            match act.as_str() {
                "scan" => trigger_toast(&w, &sim, "Scanning document (simulator)"),
                "save" => trigger_toast(&w, &sim, "Photo saved"),
                "flashcards" => trigger_toast(&w, &sim, "Making flashcards (simulator)"),
                "ask" | "translate" => trigger_toast(&w, &sim, "Asking Claude (simulator)"),
                _ => {}
            }
        });
    }
}

/// Recipe steps, timer, scale and save.
pub(super) fn wire_recipe(win: &MainWindow, sim: &SharedSim, dish_img: &Image) {
    let dish_img = dish_img.clone();
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        let dish = dish_img.clone();
        win.on_recipe_goto(move |idx| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = sim.borrow_mut();
            s.recipe_step = (idx.max(0) as usize).min(SIM_STEPS.len() - 1);
            apply_recipe(&w, &s, &dish);
        });
    }
    {
        let weak = win.as_weak();
        win.on_recipe_close(move || {
            if let Some(w) = weak.upgrade() {
                w.set_recipe_visible(false);
            }
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_recipe_start_timer(move || {
            let Some(w) = weak.upgrade() else { return };
            let secs = {
                let mut s = sim.borrow_mut();
                let step = s.recipe_step.min(SIM_STEPS.len() - 1);
                let dur = SIM_STEPS[step].1.unwrap_or(240);
                s.timer_secs = Some(dur);
                s.timer_total = dur;
                dur
            };
            w.set_recipe_active_timer(format_countdown(secs).into());
            trigger_toast(
                &w,
                &sim,
                &format!("Timer started: {}", format_countdown(secs)),
            );
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_recipe_speak(move || {
            if let Some(w) = weak.upgrade() {
                trigger_toast(&w, &sim, "Speaking recipe step (simulator)");
            }
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        let dish = dish_img;
        win.on_recipe_scale(move |factor| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = sim.borrow_mut();
            s.recipe_scale = factor;
            apply_recipe(&w, &s, &dish);
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_recipe_save(move || {
            if let Some(w) = weak.upgrade() {
                trigger_toast(&w, &sim, "Recipe saved locally");
            }
        });
    }
}

/// Dismiss and snooze for the ringing alarm.
pub(super) fn wire_ringing(win: &MainWindow, sim: &SharedSim) {
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_dismiss_ringing(move || {
            if let Some(w) = weak.upgrade() {
                w.set_ringing_active(false);
                trigger_toast(&w, &sim, "Alarm dismissed");
            }
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_snooze_ringing(move || {
            if let Some(w) = weak.upgrade() {
                w.set_ringing_active(false);
                trigger_toast(&w, &sim, "Snoozed for 9 minutes");
            }
        });
    }
}
