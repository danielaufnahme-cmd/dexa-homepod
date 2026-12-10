//! Recipe web-page fetcher, pure-Rust HTML stripper, Claude JSON extractor,
//! image extraction, quantity scaling, unit toggling, saved favorites, and step/timer controller.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::bus::{Bus, Command, Event, Recipe};
use crate::config::Config;
use crate::services::ServiceState;

const MAX_STRIPPED_BYTES: usize = 12 * 1024; // 12 KB cap for Claude prompt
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
            .user_agent("Mozilla/5.0 (X11; Linux armv7l) DexaHomepot/0.1")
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

pub fn scale_recipe(recipe: &mut Recipe, factor: f32) {
    for ing in &mut recipe.ingredients {
        *ing = scale_quantities_in_text(ing, factor, false);
    }
    for st in &mut recipe.steps {
        st.text = scale_quantities_in_text(&st.text, factor, true);
    }
    recipe.servings = scale_servings_label(&recipe.servings, factor);
}

fn scale_servings_label(servings: &str, factor: f32) -> String {
    let trimmed = servings.trim();
    if trimmed.is_empty() {
        return format!("{}x", format_qty(factor as f64, false));
    }
    let scaled = scale_quantities_in_text(trimmed, factor, false);
    if scaled != trimmed {
        if let Some((num_str, rest)) = scaled.split_once(' ') {
            if let Ok(n) = num_str.parse::<f64>() {
                if rest.eq_ignore_ascii_case("serving") && (n - 1.0).abs() > 1e-6 {
                    return format!("{num_str} servings");
                }
                if rest.eq_ignore_ascii_case("servings") && (n - 1.0).abs() <= 1e-6 {
                    return format!("{num_str} serving");
                }
            }
        }
        scaled
    } else {
        format!("{trimmed} ({}x)", format_qty(factor as f64, false))
    }
}

pub fn convert_recipe_units(recipe: &mut Recipe, to_imperial: bool) {
    for ing in &mut recipe.ingredients {
        *ing = convert_units_in_text(ing, to_imperial);
    }
    for st in &mut recipe.steps {
        st.text = convert_units_in_text(&st.text, to_imperial);
    }
}

fn detect_prefers_imperial_target(recipe: &Recipe) -> bool {
    let mut metric_hits = 0usize;
    let mut imperial_hits = 0usize;
    let all_text = recipe
        .ingredients
        .iter()
        .chain(recipe.steps.iter().map(|s| &s.text))
        .cloned()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    for marker in ["°c", " c ", "grams", "gram", " ml", "ml ", "kg"] {
        if all_text.contains(marker) {
            metric_hits += 1;
        }
    }
    for marker in ["°f", " f ", "oz", "ounce", "cup", "cups"] {
        if all_text.contains(marker) {
            imperial_hits += 1;
        }
    }
    metric_hits >= imperial_hits
}

fn unicode_fraction_value(c: char) -> Option<f64> {
    match c {
        '½' => Some(0.5),
        '⅓' => Some(1.0 / 3.0),
        '⅔' => Some(2.0 / 3.0),
        '¼' => Some(0.25),
        '¾' => Some(0.75),
        '⅕' => Some(0.2),
        '⅖' => Some(0.4),
        '⅗' => Some(0.6),
        '⅘' => Some(0.8),
        '⅙' => Some(1.0 / 6.0),
        '⅚' => Some(5.0 / 6.0),
        '⅛' => Some(0.125),
        '⅜' => Some(0.375),
        '⅝' => Some(0.625),
        '⅞' => Some(0.875),
        _ => None,
    }
}

/// Parse a single quantity starting at `s[0..]` (integers, decimals, `1/2`, `1 1/2`, `½`, `1½`).
/// Returns `(value, byte_len_consumed, had_fraction)`.
fn parse_quantity_at(s: &str) -> Option<(f64, usize, bool)> {
    let first = s.chars().next()?;
    if let Some(uf) = unicode_fraction_value(first) {
        return Some((uf, first.len_utf8(), true));
    }
    if !first.is_ascii_digit() {
        return None;
    }

    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }

    // Decimal like `1.5`
    if i < bytes.len() && bytes[i] == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let val: f64 = s[..i].parse().ok()?;
        return Some((val, i, false));
    }

    let whole: f64 = s[..i].parse().ok()?;

    // Attached unicode fraction like `1½`
    if let Some(ch) = s[i..].chars().next() {
        if let Some(uf) = unicode_fraction_value(ch) {
            return Some((whole + uf, i + ch.len_utf8(), true));
        }
    }

    // Simple fraction `a/b` (avoid dates like `12/07/2026`)
    if bytes.get(i) == Some(&b'/') && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
        let mut j = i + 1;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if bytes.get(j) != Some(&b'/') {
            let den: f64 = s[i + 1..j].parse().ok()?;
            if den > 0.0 {
                return Some((whole / den, j, true));
            }
        }
    }

    // Mixed fraction `1 1/2`
    let mut sp = i;
    while sp < bytes.len() && bytes[sp] == b' ' {
        sp += 1;
    }
    if sp > i && bytes.get(sp).is_some_and(u8::is_ascii_digit) {
        let mut n_end = sp;
        while n_end < bytes.len() && bytes[n_end].is_ascii_digit() {
            n_end += 1;
        }
        if bytes.get(n_end) == Some(&b'/') && bytes.get(n_end + 1).is_some_and(u8::is_ascii_digit) {
            let mut d_end = n_end + 1;
            while d_end < bytes.len() && bytes[d_end].is_ascii_digit() {
                d_end += 1;
            }
            if bytes.get(d_end) != Some(&b'/') {
                let num: f64 = s[sp..n_end].parse().ok()?;
                let den: f64 = s[n_end + 1..d_end].parse().ok()?;
                if den > 0.0 {
                    return Some((whole + num / den, d_end, true));
                }
            }
        }
    }

    Some((whole, i, false))
}

fn next_unit_token(s: &str) -> (&str, bool) {
    let trimmed = s.trim_start();
    if trimmed.starts_with('°') {
        let after = &trimmed['°'.len_utf8()..];
        let after_trim = after.trim_start();
        if let Some(ch) = after_trim.chars().next() {
            if ch == 'c' || ch == 'C' {
                return ("°c", true);
            }
            if ch == 'f' || ch == 'F' {
                return ("°f", true);
            }
        }
        return ("°", true);
    }
    if trimmed.starts_with('%') {
        return ("%", true);
    }
    let end = trimmed
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(trimmed.len());
    (&trimmed[..end], false)
}

fn is_skip_unit(unit_lower: &str) -> bool {
    matches!(
        unit_lower,
        "°" | "°c"
            | "°f"
            | "degree"
            | "degrees"
            | "%"
            | "s"
            | "sec"
            | "secs"
            | "second"
            | "seconds"
            | "min"
            | "mins"
            | "minute"
            | "minutes"
            | "hr"
            | "hrs"
            | "hour"
            | "hours"
            | "cm"
            | "mm"
            | "inch"
            | "inches"
    )
}

fn is_cooking_unit(unit_lower: &str) -> bool {
    matches!(
        unit_lower,
        "g" | "gram"
            | "grams"
            | "kg"
            | "mg"
            | "oz"
            | "ounce"
            | "ounces"
            | "lb"
            | "lbs"
            | "pound"
            | "pounds"
            | "ml"
            | "l"
            | "liter"
            | "liters"
            | "dl"
            | "cl"
            | "cup"
            | "cups"
            | "tbsp"
            | "tablespoon"
            | "tablespoons"
            | "tsp"
            | "teaspoon"
            | "teaspoons"
            | "clove"
            | "cloves"
            | "slice"
            | "slices"
            | "piece"
            | "pieces"
            | "pinch"
            | "pinches"
            | "can"
            | "cans"
            | "bunch"
            | "bunches"
            | "egg"
            | "eggs"
            | "stick"
            | "sticks"
            | "drop"
            | "drops"
            | "handful"
            | "handfuls"
            | "sprig"
            | "sprigs"
            | "head"
            | "heads"
            | "stalk"
            | "stalks"
            | "fillet"
            | "fillets"
            | "sheet"
            | "sheets"
            | "dash"
            | "dashes"
            | "serving"
            | "servings"
            | "portion"
            | "portions"
    )
}

fn is_range_sep(s: &str) -> Option<usize> {
    let mut i = 0usize;
    let b = s.as_bytes();
    while i < b.len() && b[i] == b' ' {
        i += 1;
    }
    if s[i..].starts_with('-') || s[i..].starts_with('–') {
        let sep_len = s[i..].chars().next().unwrap().len_utf8();
        let mut j = i + sep_len;
        while j < b.len() && b[j] == b' ' {
            j += 1;
        }
        return Some(j);
    }
    if s[i..].to_ascii_lowercase().starts_with("to ") && i > 0 {
        let mut j = i + 3;
        while j < b.len() && b[j] == b' ' {
            j += 1;
        }
        return Some(j);
    }
    None
}

pub fn format_qty(val: f64, prefer_fraction: bool) -> String {
    if !val.is_finite() || val <= 0.0 {
        return "0".into();
    }
    if prefer_fraction && val < 12.0 {
        let whole = val.floor();
        let frac = val - whole;
        if frac < 0.025 {
            return format!("{}", (whole.max(1.0)) as u64);
        }
        if 1.0 - frac < 0.025 {
            return format!("{}", (whole + 1.0) as u64);
        }
        const FRACS: &[(u64, u64)] = &[
            (1, 8),
            (1, 4),
            (1, 3),
            (3, 8),
            (1, 2),
            (5, 8),
            (2, 3),
            (3, 4),
            (7, 8),
        ];
        for &(n, d) in FRACS {
            if (frac - (n as f64 / d as f64)).abs() <= 0.025 {
                if whole >= 1.0 {
                    return format!("{} {n}/{d}", whole as u64);
                }
                return format!("{n}/{d}");
            }
        }
    }
    let rounded = (val * 100.0).round() / 100.0;
    if (rounded - rounded.round()).abs() < 1e-4 {
        format!("{}", rounded.round() as i64)
    } else {
        let s = format!("{rounded:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

pub fn scale_quantities_in_text(text: &str, factor: f32, is_step: bool) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut i = 0usize;
    let factor64 = factor as f64;

    while i < text.len() {
        let prev_char = text[..i].chars().next_back();
        let boundary_ok = match prev_char {
            None => true,
            Some(c) => !c.is_ascii_alphanumeric() && c != '.' && c != '/' && c != '#',
        };

        if boundary_ok {
            if let Some((q1, len1, frac1)) = parse_quantity_at(&text[i..]) {
                let after1 = i + len1;
                // Check for range `q1 - q2` or `q1 to q2`
                let range_match = is_range_sep(&text[after1..]).and_then(|sep_len| {
                    parse_quantity_at(&text[after1 + sep_len..])
                        .map(|(q2, len2, frac2)| (sep_len, q2, len2, frac2))
                });

                let (end_pos, is_range) = match range_match {
                    Some((sep_len, _, len2, _)) => (after1 + sep_len + len2, true),
                    None => (after1, false),
                };

                let (unit_raw, _) = next_unit_token(&text[end_pos..]);
                let unit_lower = unit_raw.to_ascii_lowercase();
                let preceded_by_step = text[..i].to_ascii_lowercase().ends_with("step ");

                let should_scale = if is_skip_unit(&unit_lower) || preceded_by_step {
                    false
                } else if is_step {
                    is_cooking_unit(&unit_lower) || frac1
                } else {
                    true
                };

                if should_scale {
                    let metric_unit = matches!(
                        unit_lower.as_str(),
                        "g" | "gram" | "grams" | "kg" | "mg" | "ml" | "l"
                    );
                    if is_range {
                        let (sep_len, q2, _, frac2) = range_match.unwrap();
                        let s1 = format_qty(q1 * factor64, (frac1 || frac2) && !metric_unit);
                        let s2 = format_qty(q2 * factor64, (frac1 || frac2) && !metric_unit);
                        out.push_str(&s1);
                        out.push_str(&text[after1..after1 + sep_len]);
                        out.push_str(&s2);
                    } else {
                        out.push_str(&format_qty(q1 * factor64, frac1 && !metric_unit));
                    }
                    i = end_pos;
                    continue;
                }
            }
        }

        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub fn convert_units_in_text(text: &str, to_imperial: bool) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut i = 0usize;

    while i < text.len() {
        let prev_char = text[..i].chars().next_back();
        let boundary_ok = match prev_char {
            None => true,
            Some(c) => !c.is_ascii_alphanumeric() && c != '.' && c != '/',
        };

        if boundary_ok {
            if let Some((val, num_len, _)) = parse_quantity_at(&text[i..]) {
                let after_num = &text[i + num_len..];
                let ws_len = after_num.len() - after_num.trim_start().len();
                let unit_slice = &after_num[ws_len..];
                if let Some((replacement, unit_bytes)) =
                    match_and_convert_unit(val, unit_slice, to_imperial)
                {
                    out.push_str(&replacement);
                    i += num_len + ws_len + unit_bytes;
                    continue;
                }
            }
        }

        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn match_and_convert_unit(
    val: f64,
    unit_slice: &str,
    to_imperial: bool,
) -> Option<(String, usize)> {
    // Handle `°C` / `°F` (and `° C` / `° F`)
    if unit_slice.starts_with('°') {
        let deg_len = '°'.len_utf8();
        let after_deg = &unit_slice[deg_len..];
        let inner_ws = after_deg.len() - after_deg.trim_start().len();
        let ch = after_deg[inner_ws..].chars().next()?;
        let next_after = after_deg[inner_ws + ch.len_utf8()..].chars().next();
        if next_after.is_some_and(|c| c.is_ascii_alphabetic()) {
            return None;
        }
        if to_imperial && (ch == 'c' || ch == 'C') {
            let f = (val * 9.0 / 5.0 + 32.0).round() as i64;
            return Some((format!("{f}°F"), deg_len + inner_ws + ch.len_utf8()));
        }
        if !to_imperial && (ch == 'f' || ch == 'F') {
            let c = ((val - 32.0) * 5.0 / 9.0).round() as i64;
            return Some((format!("{c}°C"), deg_len + inner_ws + ch.len_utf8()));
        }
        return None;
    }

    let word_len = unit_slice
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(unit_slice.len());
    if word_len == 0 {
        return None;
    }
    let word = &unit_slice[..word_len];
    let lower = word.to_ascii_lowercase();

    if to_imperial {
        match lower.as_str() {
            "g" | "gram" | "grams" => {
                let oz = val / 28.3495;
                let s = format_decimal_1(oz);
                Some((format!("{s} oz"), word_len))
            }
            "ml" | "milliliter" | "milliliters" => {
                let cups = val / 240.0;
                let label = if (cups - 1.0).abs() < 0.03 {
                    "cup"
                } else {
                    "cups"
                };
                Some((format!("{} {label}", format_qty(cups, true)), word_len))
            }
            _ => None,
        }
    } else {
        match lower.as_str() {
            "oz" | "ounce" | "ounces" => {
                let g = (val * 28.3495).round() as i64;
                Some((format!("{g} g"), word_len))
            }
            "cup" | "cups" => {
                let ml = (val * 240.0).round() as i64;
                Some((format!("{ml} ml"), word_len))
            }
            _ => None,
        }
    }
}

fn format_decimal_1(v: f64) -> String {
    let r = (v * 10.0).round() / 10.0;
    if (r - r.round()).abs() < 1e-4 {
        format!("{}", r.round() as i64)
    } else {
        format!("{r:.1}")
    }
}

pub fn parse_recipe_json(raw: &str) -> Result<Recipe> {
    let trimmed = raw.trim();
    let json_slice = if let Some(start) = trimmed.find('{') {
        if let Some(end) = trimmed.rfind('}') {
            &trimmed[start..=end]
        } else {
            trimmed
        }
    } else {
        trimmed
    };
    let recipe: Recipe = serde_json::from_str(json_slice).context("parse recipe JSON")?;
    anyhow::ensure!(!recipe.title.trim().is_empty(), "Recipe title was empty");
    Ok(recipe)
}

fn resolve_url_against(raw: &str, base_url: &str) -> Option<String> {
    let clean = decode_html_entities(raw.trim());
    if clean.is_empty() || clean.starts_with("data:") {
        return None;
    }
    if let Ok(base) = reqwest::Url::parse(base_url) {
        if let Ok(joined) = base.join(&clean) {
            return Some(joined.to_string());
        }
    }
    if clean.starts_with("http://") || clean.starts_with("https://") {
        Some(clean)
    } else {
        None
    }
}

/// Extract an attribute value (case-insensitive attr name) from an HTML tag slice like `<meta ...>`.
fn extract_html_attr(tag: &str, attr_name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let needle = attr_name.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut pos = 0usize;

    while let Some(rel) = lower[pos..].find(&needle) {
        let idx = pos + rel;
        let prev_ok = idx == 0 || bytes[idx - 1].is_ascii_whitespace();
        let after_name = idx + needle.len();
        if prev_ok {
            let mut j = after_name;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if bytes.get(j) == Some(&b'=') {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if let Some(&q) = bytes.get(j) {
                    if q == b'"' || q == b'\'' {
                        if let Some(end_q) = tag[j + 1..].find(q as char) {
                            return Some(tag[j + 1..j + 1 + end_q].to_string());
                        }
                    } else {
                        let end_u = tag[j..]
                            .find(|c: char| c.is_ascii_whitespace() || c == '>')
                            .unwrap_or(tag.len() - j);
                        return Some(tag[j..j + end_u].to_string());
                    }
                }
            }
        }
        pos = after_name.max(pos + 1);
    }
    None
}

/// Extract `og:image` meta tag or first non-tiny `<img>` `src` resolved against `base_url`.
pub fn extract_recipe_image_url(html: &str, base_url: &str) -> String {
    let lower = html.to_ascii_lowercase();

    // 1. Prefer <meta property="og:image" content="..."> (or twitter:image)
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("<meta") {
        let start = pos + rel;
        let Some(gt) = html[start..].find('>') else {
            break;
        };
        let tag = &html[start..=start + gt];
        let prop = extract_html_attr(tag, "property")
            .or_else(|| extract_html_attr(tag, "name"))
            .unwrap_or_default()
            .to_ascii_lowercase();
        if prop == "og:image" || prop == "og:image:url" || prop == "twitter:image" {
            if let Some(content) = extract_html_attr(tag, "content") {
                if let Some(resolved) = resolve_url_against(&content, base_url) {
                    return resolved;
                }
            }
        }
        pos = start + gt + 1;
    }

    // 2. Fallback: first non-tiny <img> src (skip icons, SVGs, data URIs, < 80px images)
    pos = 0;
    while let Some(rel) = lower[pos..].find("<img") {
        let start = pos + rel;
        let Some(gt) = html[start..].find('>') else {
            break;
        };
        let tag = &html[start..=start + gt];

        let width_ok = extract_html_attr(tag, "width")
            .and_then(|w| w.trim_end_matches("px").trim().parse::<u32>().ok())
            .is_none_or(|w| w >= 80);
        let height_ok = extract_html_attr(tag, "height")
            .and_then(|h| h.trim_end_matches("px").trim().parse::<u32>().ok())
            .is_none_or(|h| h >= 80);

        if width_ok && height_ok {
            let src = extract_html_attr(tag, "src")
                .filter(|s| !s.trim().starts_with("data:"))
                .or_else(|| extract_html_attr(tag, "data-src"))
                .or_else(|| extract_html_attr(tag, "data-lazy-src"));
            if let Some(raw_src) = src {
                let s_low = raw_src.to_ascii_lowercase();
                if !s_low.ends_with(".svg")
                    && !s_low.contains("favicon")
                    && !s_low.contains("1x1")
                    && !s_low.contains("pixel")
                {
                    if let Some(resolved) = resolve_url_against(&raw_src, base_url) {
                        return resolved;
                    }
                }
            }
        }
        pos = start + gt + 1;
    }

    String::new()
}

/// Pure-Rust HTML stripper: removes `<script>`, `<style>`, `<noscript>`, `<svg>`, comments, and tags,
/// decodes common entities, collapses whitespace, and caps output at 12 KB.
pub fn strip_html(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let bytes = html.as_bytes();
    let mut cleaned = String::with_capacity(html.len().min(MAX_STRIPPED_BYTES));
    let mut i = 0usize;

    while i < bytes.len() && cleaned.len() < MAX_STRIPPED_BYTES * 2 {
        if lower[i..].starts_with("<!--") {
            if let Some(end) = lower[i + 4..].find("-->") {
                i += 4 + end + 3;
                continue;
            } else {
                break;
            }
        }
        if bytes[i] == b'<' {
            let mut skipped_block = false;
            for tag in ["script", "style", "noscript", "svg"] {
                let open = format!("<{tag}");
                if lower[i..].starts_with(&open)
                    && lower
                        .as_bytes()
                        .get(i + open.len())
                        .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>')
                {
                    let close = format!("</{tag}>");
                    if let Some(end) = lower[i..].find(&close) {
                        i += end + close.len();
                    } else {
                        i = bytes.len();
                    }
                    skipped_block = true;
                    break;
                }
            }
            if skipped_block {
                cleaned.push(' ');
                continue;
            }
            if let Some(gt) = html[i..].find('>') {
                i += gt + 1;
                cleaned.push(' ');
                continue;
            }
        }
        let ch = html[i..].chars().next().unwrap();
        cleaned.push(ch);
        i += ch.len_utf8();
    }

    let decoded = decode_html_entities(&cleaned);
    let collapsed = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_utf8_bytes(&collapsed, MAX_STRIPPED_BYTES).to_string()
}

fn decode_html_entities(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&deg;", "°")
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_stripper_removes_scripts_styles_and_caps_12kb() {
        let html = format!(
            "<html><head><style>body{{color:red}}</style><script>alert('ads');</script></head>\
             <body><!-- comment --><h1>Pasta &amp; Sauce</h1><p>{}</p></body></html>",
            "word ".repeat(4000)
        );
        let out = strip_html(&html);
        assert!(!out.contains("alert"));
        assert!(!out.contains("color:red"));
        assert!(!out.contains("comment"));
        assert!(out.starts_with("Pasta & Sauce"));
        assert!(out.len() <= MAX_STRIPPED_BYTES);
    }

    #[test]
    fn extracts_og_image_and_fallback_img_resolved_against_base() {
        let html_og = r#"<html><head>
            <meta property="og:image" content="/images/pasta.jpg?w=800&amp;q=80">
        </head><body><img src="/tiny.png" width="16" height="16"></body></html>"#;
        assert_eq!(
            extract_recipe_image_url(html_og, "https://cooking.example.com/recipes/pasta"),
            "https://cooking.example.com/images/pasta.jpg?w=800&q=80"
        );

        let html_img = r#"<html><body>
            <img src="/logo.png" width="32" height="32">
            <img src="../photos/soup.webp" width="600" height="400">
        </body></html>"#;
        assert_eq!(
            extract_recipe_image_url(html_img, "https://example.com/posts/soup/index.html"),
            "https://example.com/posts/photos/soup.webp"
        );
    }

    #[test]
    fn scales_integers_decimals_fractions_unicode_and_ranges() {
        assert_eq!(
            scale_quantities_in_text("200g flour", 1.5, false),
            "300g flour"
        );
        assert_eq!(
            scale_quantities_in_text("1/2 cup sugar", 2.0, false),
            "1 cup sugar"
        );
        assert_eq!(
            scale_quantities_in_text("1 1/2 tsp salt", 2.0, false),
            "3 tsp salt"
        );
        assert_eq!(
            scale_quantities_in_text("½ cup milk", 0.5, false),
            "1/4 cup milk"
        );
        assert_eq!(
            scale_quantities_in_text("2-3 cloves garlic", 2.0, false),
            "4-6 cloves garlic"
        );
        assert_eq!(
            scale_quantities_in_text("1.5 kg potatoes", 2.0, false),
            "3 kg potatoes"
        );

        // Steps preserve temperatures and cooking durations
        assert_eq!(
            scale_quantities_in_text(
                "Bake at 180°C for 25 minutes, then add 200g cheese and 1/2 cup cream.",
                2.0,
                true
            ),
            "Bake at 180°C for 25 minutes, then add 400g cheese and 1 cup cream."
        );
    }

    #[test]
    fn toggles_recipe_units_between_metric_and_imperial() {
        assert_eq!(
            convert_units_in_text("283 g flour, 240 ml milk, bake at 180°C", true),
            "10 oz flour, 1 cup milk, bake at 356°F"
        );
        assert_eq!(
            convert_units_in_text("10 oz flour, 1 cup milk, bake at 356°F", false),
            "283 g flour, 240 ml milk, bake at 180°C"
        );
        // Does not corrupt words starting with 'g' like garlic
        assert_eq!(
            convert_units_in_text("2 green onions and 3 garlic cloves", true),
            "2 green onions and 3 garlic cloves"
        );
    }

    #[test]
    fn parses_fenced_recipe_json() {
        let raw = "```json\n{\
            \"title\": \"Garlic Pasta\",\
            \"source\": \"example.com\",\
            \"image_url\": \"\",\
            \"servings\": \"2\",\
            \"total_time\": \"20 min\",\
            \"ingredients\": [\"200g spaghetti\", \"3 cloves garlic\"],\
            \"steps\": [{\"text\": \"Boil pasta\", \"timer_s\": 480}]\
        }\n```";
        let r = parse_recipe_json(raw).unwrap();
        assert_eq!(r.title, "Garlic Pasta");
        assert_eq!(r.steps[0].timer_s, Some(480));
    }

    #[tokio::test]
    async fn goto_step_and_saved_recipes_and_scale_units() {
        let dir = std::env::temp_dir().join(format!("homepot-recipe-step-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let cfg = Arc::new(Config::default());
        let st = ServiceState::new_for_test(bus, cfg, dir.clone());
        st.recipe.set_for_test(Recipe {
            title: "Tea".into(),
            source: "test".into(),
            image_url: String::new(),
            servings: "1 serving".into(),
            total_time: "5 min".into(),
            ingredients: vec!["240 ml water".into(), "1 tsp honey".into()],
            steps: vec![
                crate::bus::RecipeStep {
                    text: "Boil 240 ml water".into(),
                    timer_s: None,
                },
                crate::bus::RecipeStep {
                    text: "Steep tea".into(),
                    timer_s: Some(180),
                },
            ],
        });

        let msg = goto_step(&st, 1).unwrap();
        assert!(msg.contains("180-second timer"));
        let (timers, _, _) = st.timers.list_all();
        assert_eq!(timers.len(), 1);
        assert_eq!(timers[0].total_s, 180);

        let scaled = scale_current_recipe(&st, 2.0).unwrap();
        assert_eq!(scaled.ingredients[0], "480 ml water");
        assert_eq!(scaled.servings, "2 servings");

        let (toggled, to_imp) = toggle_recipe_units(&st).unwrap();
        assert!(to_imp);
        assert_eq!(toggled.ingredients[0], "2 cups water");

        st.recipe.save_current_recipe().unwrap();
        assert_eq!(st.recipe.list_saved_recipes().len(), 1);
        st.recipe.close();
        assert!(st.recipe.current().is_none());
        let reopened = st.recipe.open_saved_recipe("tea").unwrap();
        assert_eq!(reopened.title, "Tea");
        assert!(st.recipe.delete_saved_recipe("1").unwrap());
        assert!(st.recipe.list_saved_recipes().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
