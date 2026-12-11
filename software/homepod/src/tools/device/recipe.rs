//! Voice tool: step-by-step recipe control.

use serde_json::{json, Value};

use crate::services;
use crate::services::recipe;
use crate::tools::async_trait_shim::BoxFuture;
use crate::tools::{Tool, ToolCtx};

pub struct RecipeControlTool;
impl Tool for RecipeControlTool {
    fn spec(&self) -> Value {
        json!({
            "name": "recipe_control",
            "description": "Open a recipe URL, navigate/speak steps, start step timer, scale servings, toggle units (°C/°F, g/oz, ml/cups), or save/open/list/delete favorite recipes.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": [
                            "open_url", "next", "prev", "goto", "current", "ingredients", "close",
                            "start_step_timer", "speak_step", "scale", "toggle_units",
                            "save", "list_saved", "open_saved", "delete_saved"
                        ]
                    },
                    "url": { "type": "string", "description": "Recipe web page URL when action is open_url" },
                    "step": { "type": "integer", "minimum": 1, "description": "1-based step number when action is goto" },
                    "factor": { "type": "number", "minimum": 0.1, "maximum": 20.0, "description": "Scaling multiplier when action is scale (e.g. 0.5 or 2.0)" },
                    "query": { "type": "string", "description": "Saved recipe title or 1-based index for open_saved / delete_saved" }
                },
                "required": ["action"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let state = services::state_or_init(&ctx);
            let action = input.get("action").and_then(Value::as_str).unwrap_or("");
            match action {
                "open_url" => {
                    let url = input
                        .get("url")
                        .and_then(Value::as_str)
                        .ok_or_else(|| anyhow::anyhow!("url is required"))?;
                    let r = state.recipe.fetch_and_open(url).await?;
                    Ok(format!(
                        "Opened recipe '{}' ({} ingredients, {} steps).",
                        r.title,
                        r.ingredients.len(),
                        r.steps.len()
                    ))
                }
                "next" => recipe::step_relative(&state, 1),
                "prev" => recipe::step_relative(&state, -1),
                "goto" => {
                    let step_1 = input
                        .get("step")
                        .and_then(Value::as_u64)
                        .unwrap_or(1)
                        .max(1) as usize;
                    recipe::goto_step(&state, step_1 - 1)
                }
                "current" => match state.recipe.current() {
                    Some(a) => {
                        let st = a
                            .recipe
                            .steps
                            .get(a.step)
                            .map(|s| s.text.as_str())
                            .unwrap_or("");
                        Ok(format!(
                            "{} — Step {} of {}: {}",
                            a.recipe.title,
                            a.step + 1,
                            a.recipe.steps.len(),
                            st
                        ))
                    }
                    None => Ok("No recipe is currently open.".into()),
                },
                "ingredients" => match state.recipe.current() {
                    Some(a) => Ok(format!(
                        "Ingredients for {}:\n- {}",
                        a.recipe.title,
                        a.recipe.ingredients.join("\n- ")
                    )),
                    None => Ok("No recipe is currently open.".into()),
                },
                "start_step_timer" => recipe::start_current_step_timer(&state),
                "speak_step" => recipe::speak_current_step(&state),
                "scale" => {
                    let factor = input
                        .get("factor")
                        .and_then(Value::as_f64)
                        .ok_or_else(|| anyhow::anyhow!("factor is required to scale recipe"))?
                        as f32;
                    let r = recipe::scale_current_recipe(&state, factor)?;
                    Ok(format!("Scaled '{}' (servings: {}).", r.title, r.servings))
                }
                "toggle_units" => {
                    let (r, to_imperial) = recipe::toggle_recipe_units(&state)?;
                    Ok(format!(
                        "Converted '{}' to {} units.",
                        r.title,
                        if to_imperial {
                            "US (°F/oz/cups)"
                        } else {
                            "metric (°C/g/ml)"
                        }
                    ))
                }
                "save" => {
                    let r = state.recipe.save_current_recipe()?;
                    Ok(format!("Saved '{}' to favorite recipes.", r.title))
                }
                "list_saved" => {
                    let saved = state.recipe.list_saved_recipes();
                    if saved.is_empty() {
                        Ok("No saved favorite recipes yet.".into())
                    } else {
                        Ok(saved
                            .iter()
                            .enumerate()
                            .map(|(i, r)| format!("{}. {} ({})", i + 1, r.title, r.source))
                            .collect::<Vec<_>>()
                            .join("\n"))
                    }
                }
                "open_saved" => {
                    let q = input
                        .get("query")
                        .and_then(Value::as_str)
                        .ok_or_else(|| anyhow::anyhow!("query is required for open_saved"))?;
                    let r = state.recipe.open_saved_recipe(q)?;
                    Ok(format!(
                        "Opened saved recipe '{}' ({} steps).",
                        r.title,
                        r.steps.len()
                    ))
                }
                "delete_saved" => {
                    let q = input
                        .get("query")
                        .and_then(Value::as_str)
                        .ok_or_else(|| anyhow::anyhow!("query is required for delete_saved"))?;
                    if state.recipe.delete_saved_recipe(q)? {
                        Ok(format!("Deleted saved recipe matching '{q}'."))
                    } else {
                        Ok(format!("No saved recipe matching '{q}'."))
                    }
                }
                "close" => {
                    state.recipe.close();
                    Ok("Closed recipe view.".into())
                }
                other => anyhow::bail!("Unknown recipe_control action '{other}'"),
            }
        })
    }
}
