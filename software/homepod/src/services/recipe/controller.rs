//! Recipe step controller: jump between steps, step timers, speaking a step, scaling and unit toggling of the active recipe.

use anyhow::Result;

use super::quantity::format_qty;
use super::scaling::{convert_recipe_units, detect_prefers_imperial_target, scale_recipe};
use crate::bus::{Command, Event, Recipe};
use crate::services::ServiceState;

pub fn goto_step(state: &ServiceState, idx: usize) -> Result<String> {
    let (step_text, timer_s, total, clamped) = {
        let mut g = state.recipe.active.lock().unwrap();
        let active = g
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("No recipe is currently open."))?;
        if active.recipe.steps.is_empty() {
            anyhow::bail!("This recipe has no steps.");
        }
        let clamped = idx.min(active.recipe.steps.len() - 1);
        active.step = clamped;
        let st = &active.recipe.steps[clamped];
        (
            st.text.clone(),
            st.timer_s,
            active.recipe.steps.len(),
            clamped,
        )
    };

    state.bus.emit(Event::RecipeStep(clamped));
    let step_num = clamped + 1;
    if let Some(secs) = timer_s.filter(|&s| s > 0) {
        let label = format!("Recipe step {step_num}");
        let _ = state.timers.add_timer(secs, &label);
        state.bus.emit(Event::Toast(format!(
            "Step {step_num} timer started ({secs}s)"
        )));
        return Ok(format!(
            "Step {step_num} of {total}: {step_text} (Started a {secs}-second timer automatically.)"
        ));
    }
    Ok(format!("Step {step_num} of {total}: {step_text}"))
}

pub fn step_relative(state: &ServiceState, delta: isize) -> Result<String> {
    let target = {
        let g = state.recipe.active.lock().unwrap();
        let active = g
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("No recipe is currently open."))?;
        if delta < 0 {
            active.step.saturating_sub((-delta) as usize)
        } else {
            active.step + (delta as usize)
        }
    };
    goto_step(state, target)
}

pub fn start_current_step_timer(state: &ServiceState) -> Result<String> {
    let (step_num, timer_s) = {
        let g = state.recipe.active.lock().unwrap();
        let active = g
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("No recipe is currently open."))?;
        let st = active
            .recipe
            .steps
            .get(active.step)
            .ok_or_else(|| anyhow::anyhow!("This recipe has no steps."))?;
        (active.step + 1, st.timer_s)
    };

    if let Some(secs) = timer_s.filter(|&s| s > 0) {
        let label = format!("Recipe step {step_num}");
        state.timers.add_timer(secs, &label)?;
        let msg = format!("Step {step_num} timer started ({secs}s)");
        state.bus.emit(Event::Toast(msg.clone()));
        Ok(msg)
    } else {
        state
            .bus
            .emit(Event::Toast(format!("Step {step_num} has no timer")));
        Ok(format!("Step {step_num} has no timer."))
    }
}

pub fn speak_current_step(state: &ServiceState) -> Result<String> {
    let (step_num, step_text) = {
        let g = state.recipe.active.lock().unwrap();
        let active = g
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("No recipe is currently open."))?;
        let st = active
            .recipe
            .steps
            .get(active.step)
            .ok_or_else(|| anyhow::anyhow!("This recipe has no steps."))?;
        (active.step + 1, st.text.clone())
    };
    let spoken = format!("Step {step_num}: {step_text}");
    state.bus.send(Command::Speak(spoken.clone()));
    Ok(spoken)
}

pub fn scale_current_recipe(state: &ServiceState, factor: f32) -> Result<Recipe> {
    anyhow::ensure!(
        factor.is_finite() && factor > 0.0,
        "Scale factor must be positive"
    );
    let updated = {
        let mut g = state.recipe.active.lock().unwrap();
        let active = g
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("No recipe is currently open."))?;
        scale_recipe(&mut active.recipe, factor);
        active.recipe.clone()
    };
    state.bus.emit(Event::Recipe(Some(updated.clone())));
    state.bus.emit(Event::Toast(format!(
        "Scaled recipe x{} ({})",
        format_qty(factor as f64, false),
        if updated.servings.is_empty() {
            "updated"
        } else {
            &updated.servings
        }
    )));
    Ok(updated)
}

pub fn toggle_recipe_units(state: &ServiceState) -> Result<(Recipe, bool)> {
    let (updated, to_imperial) = {
        let mut g = state.recipe.active.lock().unwrap();
        let active = g
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("No recipe is currently open."))?;
        let to_imperial = match active.units_imperial {
            Some(prev) => !prev,
            None => detect_prefers_imperial_target(&active.recipe),
        };
        active.units_imperial = Some(to_imperial);
        convert_recipe_units(&mut active.recipe, to_imperial);
        (active.recipe.clone(), to_imperial)
    };
    state.bus.emit(Event::Recipe(Some(updated.clone())));
    state.bus.emit(Event::Toast(if to_imperial {
        "Units: °F / oz / cups".into()
    } else {
        "Units: °C / g / ml".into()
    }));
    Ok((updated, to_imperial))
}
