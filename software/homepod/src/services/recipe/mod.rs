//! Recipe web-page fetcher, pure-Rust HTML stripper, Claude JSON extractor,
//! image extraction, quantity scaling, unit toggling, saved favorites, and step/timer controller.

mod controller;
mod page;
mod quantity;
mod scaling;

// Every public name of the former single-file module stays reachable as `recipe::<name>`; some are only used by tests.
#[allow(unused_imports)]
pub use controller::{
    goto_step, scale_current_recipe, speak_current_step, start_current_step_timer, step_relative,
    toggle_recipe_units,
};
#[allow(unused_imports)]
use page::resolve_url_against;
pub use page::{extract_recipe_image_url, parse_recipe_json, strip_html};
#[allow(unused_imports)]
pub use quantity::format_qty;
#[allow(unused_imports)]
pub use scaling::{
    convert_recipe_units, convert_units_in_text, scale_quantities_in_text, scale_recipe,
};

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::bus::{Bus, Event, Recipe};
use crate::config::Config;

const DEFAULT_RECIPE_MODEL: &str = "claude-sonnet-5-5";

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
struct VoiceModelConfig {
    claude_model: String,
}

#[derive(Debug, Clone)]
pub struct ActiveRecipe {
    pub recipe: Recipe,
    pub step: usize,
    pub units_imperial: Option<bool>,
}

pub struct RecipeService {
    bus: Bus,
    config: Arc<Config>,
    http: reqwest::Client,
    recipes_path: PathBuf,
    active: Mutex<Option<ActiveRecipe>>,
    saved: Mutex<Vec<Recipe>>,
}

impl RecipeService {
    pub fn new_in(bus: Bus, config: Arc<Config>, data_dir: PathBuf) -> Self {
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(15))
            .user_agent("Mozilla/5.0 (X11; Linux armv7l) DexaHomePod/0.1")
            .build()
            .unwrap_or_default();
        let recipes_path = data_dir.join("recipes.json");
        let saved: Vec<Recipe> = std::fs::read_to_string(&recipes_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            bus,
            config,
            http,
            recipes_path,
            active: Mutex::new(None),
            saved: Mutex::new(saved),
        }
    }

    fn persist_saved(&self, list: &[Recipe]) -> Result<()> {
        if let Some(parent) = self.recipes_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = self.recipes_path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(list)?)?;
        std::fs::rename(tmp, &self.recipes_path)?;
        Ok(())
    }

    pub fn current(&self) -> Option<ActiveRecipe> {
        self.active.lock().unwrap().clone()
    }

    pub fn close(&self) {
        *self.active.lock().unwrap() = None;
        self.bus.emit(Event::Recipe(None));
    }

    #[cfg(test)]
    pub fn set_for_test(&self, recipe: Recipe) {
        *self.active.lock().unwrap() = Some(ActiveRecipe {
            recipe,
            step: 0,
            units_imperial: None,
        });
    }

    pub async fn fetch_and_open(&self, url: &str) -> Result<Recipe> {
        let trimmed_url = url.trim();
        let html = self
            .http
            .get(trimmed_url)
            .send()
            .await
            .context("fetch recipe URL")?
            .error_for_status()
            .context("recipe URL returned error status")?
            .text()
            .await?;

        let extracted_image = extract_recipe_image_url(&html, trimmed_url);
        let stripped = strip_html(&html);
        anyhow::ensure!(
            !stripped.is_empty(),
            "No readable text found on that recipe page"
        );

        let api_key = self
            .config
            .secret("ANTHROPIC_API_KEY")
            .filter(|k| !k.is_empty())
            .ok_or_else(|| anyhow::anyhow!("ANTHROPIC_API_KEY missing in secrets.toml or env"))?;

        let vcfg: VoiceModelConfig = self.config.section("voice");
        let model = if vcfg.claude_model.trim().is_empty() {
            DEFAULT_RECIPE_MODEL
        } else {
            vcfg.claude_model.trim()
        };

        let host = reqwest::Url::parse(trimmed_url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_default();

        let prompt = format!(
            "Extract the recipe from the web page text below into STRICT JSON matching this schema (no markdown, no explanation):\n\
             {{\"title\":\"string\",\"source\":\"{host}\",\"image_url\":\"\",\"servings\":\"string\",\"total_time\":\"string\",\"ingredients\":[\"...\"],\"steps\":[{{\"text\":\"short clear instruction\",\"timer_s\":null_or_integer_seconds}}]}}\n\n\
             Page text:\n{stripped}"
        );

        let body = serde_json::json!({
            "model": model,
            "max_tokens": 1600,
            "messages": [{ "role": "user", "content": prompt }]
        });

        let resp = self
            .http
            .post("https://api.anthropic.com/v1/messages")
            .header("x-api-key", api_key)
            .header("anthropic-version", "2023-06-01")
            .json(&body)
            .send()
            .await
            .context("Claude recipe extraction request")?
            .error_for_status()
            .context("Claude API error during recipe extraction")?;

        let val: serde_json::Value = resp.json().await?;
        let text = val["content"][0]["text"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Empty response from Claude"))?;

        let mut recipe = parse_recipe_json(text)?;
        if recipe.source.is_empty() {
            recipe.source = host;
        }
        if recipe.image_url.trim().is_empty() {
            recipe.image_url = extracted_image;
        } else {
            recipe.image_url = resolve_url_against(recipe.image_url.trim(), trimmed_url)
                .unwrap_or(extracted_image);
        }

        self.open_recipe(recipe.clone());
        Ok(recipe)
    }

    pub fn open_recipe(&self, recipe: Recipe) {
        *self.active.lock().unwrap() = Some(ActiveRecipe {
            recipe: recipe.clone(),
            step: 0,
            units_imperial: None,
        });
        self.bus.emit(Event::Recipe(Some(recipe.clone())));
        self.bus.emit(Event::RecipeStep(0));
        self.bus.emit(Event::WakeScreen);
        self.bus
            .emit(Event::Toast(format!("Recipe: {}", recipe.title)));
    }

    pub fn save_current_recipe(&self) -> Result<Recipe> {
        let recipe = {
            let g = self.active.lock().unwrap();
            g.as_ref()
                .map(|a| a.recipe.clone())
                .ok_or_else(|| anyhow::anyhow!("No recipe is currently open to save."))?
        };
        let mut saved = self.saved.lock().unwrap();
        if let Some(existing) = saved
            .iter_mut()
            .find(|r| r.title.eq_ignore_ascii_case(&recipe.title))
        {
            *existing = recipe.clone();
        } else {
            saved.push(recipe.clone());
        }
        self.persist_saved(&saved)?;
        drop(saved);
        self.bus
            .emit(Event::Toast(format!("Saved recipe: {}", recipe.title)));
        Ok(recipe)
    }

    pub fn list_saved_recipes(&self) -> Vec<Recipe> {
        self.saved.lock().unwrap().clone()
    }

    pub fn open_saved_recipe(&self, query: &str) -> Result<Recipe> {
        let q = query.trim();
        anyhow::ensure!(!q.is_empty(), "Provide a saved recipe name or number");
        let found = {
            let saved = self.saved.lock().unwrap();
            if let Ok(idx_1) = q.parse::<usize>() {
                idx_1.checked_sub(1).and_then(|i| saved.get(i).cloned())
            } else {
                let ql = q.to_lowercase();
                saved
                    .iter()
                    .find(|r| r.title.to_lowercase() == ql)
                    .or_else(|| saved.iter().find(|r| r.title.to_lowercase().contains(&ql)))
                    .cloned()
            }
        }
        .ok_or_else(|| anyhow::anyhow!("No saved recipe matching '{q}'"))?;
        self.open_recipe(found.clone());
        Ok(found)
    }

    pub fn delete_saved_recipe(&self, query: &str) -> Result<bool> {
        let q = query.trim();
        anyhow::ensure!(!q.is_empty(), "Provide a saved recipe name or number");
        let mut saved = self.saved.lock().unwrap();
        let before = saved.len();
        if let Ok(idx_1) = q.parse::<usize>() {
            if let Some(i) = idx_1.checked_sub(1).filter(|&i| i < saved.len()) {
                saved.remove(i);
            }
        } else {
            let ql = q.to_lowercase();
            saved.retain(|r| !r.title.to_lowercase().contains(&ql));
        }
        let removed = saved.len() != before;
        if removed {
            self.persist_saved(&saved)?;
        }
        Ok(removed)
    }
}

#[cfg(test)]
mod tests;
