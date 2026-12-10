//! Modes (translator/tutor/captions), sound guard, recipe control, bluetooth, dexa link, and settings tools.

use serde_json::{json, Value};

use crate::bus::DisplayMode;
use crate::services;
use crate::services::bluetooth;
use crate::services::dexa_link::DexaLinkClient;
use crate::services::health;
use crate::services::recipe;
use crate::tools::{async_trait_shim::BoxFuture, Tool, ToolCtx};

pub struct TranslatorTutorModeTool;
impl Tool for TranslatorTutorModeTool {
    fn spec(&self) -> Value {
        json!({
            "name": "translator_tutor_mode",
            "description": "Enable/disable Live Translator mode or Language Tutor mode (tracks daily 5-min practice streak).",
            "input_schema": {
                "type": "object",
                "properties": {
                    "mode": {
                        "type": "string",
                        "enum": ["translator", "tutor", "off"]
                    },
                    "source_lang": { "type": "string", "description": "Source language for translator (or 'auto')" },
                    "target_lang": { "type": "string", "description": "Target language for translator or tutor" },
                    "log_practice_seconds": { "type": "integer", "minimum": 1, "description": "Optional practice seconds to add to daily tutor streak" }
                },
                "required": ["mode"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let state = services::state_or_init(&ctx);
            if let Some(secs) = input.get("log_practice_seconds").and_then(Value::as_u64) {
                let st = state.modes.record_practice_seconds(secs)?;
                return Ok(format!(
                    "Logged {}s practice. Today: {}s / 300s, streak: {} days.",
                    secs, st.today_seconds, st.streak_days
                ));
            }
            let mode = input.get("mode").and_then(Value::as_str).unwrap_or("off");
            let src = input.get("source_lang").and_then(Value::as_str);
            let tgt = input.get("target_lang").and_then(Value::as_str);
            match mode {
                "translator" => {
                    let st = state.modes.set_translator(true, src, tgt)?;
                    Ok(format!(
                        "Live translator enabled ({} <-> {}).",
                        st.source_lang, st.target_lang
                    ))
                }
                "tutor" => {
                    let st = state.modes.set_tutor(true, tgt)?;
                    Ok(format!(
                        "Language tutor enabled for {} (streak: {} days, today: {}/5 min).",
                        st.tutor_lang,
                        st.streak_days,
                        st.today_seconds / 60
                    ))
                }
                "off" => {
                    state.modes.set_translator(false, None, None)?;
                    state.modes.set_tutor(false, None)?;
                    Ok("Translator and language tutor turned off.".into())
                }
                other => anyhow::bail!("Unknown mode '{other}'"),
            }
        })
    }
}

pub struct SoundGuardTool;
impl Tool for SoundGuardTool {
    fn spec(&self) -> Value {
        json!({
            "name": "sound_guard",
            "description": "Enable or disable Home Sound Guard (listens for smoke alarm, glass breaking, dog barking, baby crying and sends Telegram alerts).",
            "input_schema": {
                "type": "object",
                "properties": {
                    "enabled": { "type": "boolean" }
                },
                "required": ["enabled"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let state = services::state_or_init(&ctx);
            let enabled = input
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            state.settings.set_sound_guard(enabled)?;
            Ok(if enabled {
                "Sound guard enabled.".into()
            } else {
                "Sound guard disabled.".into()
            })
        })
    }
}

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

pub struct ConvertUnitsTool;
impl Tool for ConvertUnitsTool {
    fn spec(&self) -> Value {
        json!({
            "name": "convert_units",
            "description": "Convert cooking and weather units: Celsius/Fahrenheit, grams/ounces/kg/pounds, ml/liters/cups/tbsp/tsp/fl_oz.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "value": { "type": "number", "description": "Numeric value to convert" },
                    "from": { "type": "string", "description": "Source unit (e.g. c, f, g, oz, kg, lb, ml, l, cup, tbsp, tsp, fl_oz)" },
                    "to": { "type": "string", "description": "Target unit" }
                },
                "required": ["value", "from", "to"]
            }
        })
    }

    fn call(&self, _ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let value = input
                .get("value")
                .and_then(Value::as_f64)
                .ok_or_else(|| anyhow::anyhow!("value is required"))?;
            let from = input.get("from").and_then(Value::as_str).unwrap_or("");
            let to = input.get("to").and_then(Value::as_str).unwrap_or("");
            let (out, canonical_to) = convert_unit_value(value, from, to)?;
            Ok(format!("{value} {from} = {out:.2} {canonical_to}"))
        })
    }
}

pub fn convert_unit_value(value: f64, from: &str, to: &str) -> anyhow::Result<(f64, &'static str)> {
    fn norm(u: &str) -> String {
        u.trim()
            .to_ascii_lowercase()
            .trim_start_matches('°')
            .replace([' ', '-'], "_")
    }
    let f = norm(from);
    let t = norm(to);

    // Temperature
    let is_c = |s: &str| matches!(s, "c" | "celsius" | "deg_c");
    let is_f = |s: &str| matches!(s, "f" | "fahrenheit" | "deg_f");
    if is_c(&f) && is_f(&t) {
        return Ok((value * 9.0 / 5.0 + 32.0, "°F"));
    }
    if is_f(&f) && is_c(&t) {
        return Ok(((value - 32.0) * 5.0 / 9.0, "°C"));
    }

    // Weight -> grams
    let to_grams = |s: &str| -> Option<f64> {
        match s {
            "g" | "gram" | "grams" => Some(1.0),
            "kg" | "kilogram" | "kilograms" => Some(1000.0),
            "oz" | "ounce" | "ounces" => Some(28.349523125),
            "lb" | "lbs" | "pound" | "pounds" => Some(453.59237),
            _ => None,
        }
    };
    let weight_label = |s: &str| -> Option<&'static str> {
        match s {
            "g" | "gram" | "grams" => Some("g"),
            "kg" | "kilogram" | "kilograms" => Some("kg"),
            "oz" | "ounce" | "ounces" => Some("oz"),
            "lb" | "lbs" | "pound" | "pounds" => Some("lb"),
            _ => None,
        }
    };
    if let (Some(fg), Some(tg), Some(lbl)) = (to_grams(&f), to_grams(&t), weight_label(&t)) {
        return Ok(((value * fg) / tg, lbl));
    }

    // Volume -> ml
    let to_ml = |s: &str| -> Option<f64> {
        match s {
            "ml" | "milliliter" | "milliliters" | "millilitre" | "millilitres" => Some(1.0),
            "l" | "liter" | "liters" | "litre" | "litres" => Some(1000.0),
            "dl" | "deciliter" | "deciliters" => Some(100.0),
            "cup" | "cups" => Some(240.0),
            "tbsp" | "tablespoon" | "tablespoons" => Some(15.0),
            "tsp" | "teaspoon" | "teaspoons" => Some(5.0),
            "fl_oz" | "floz" | "fluid_ounce" | "fluid_ounces" => Some(29.5735),
            _ => None,
        }
    };
    let vol_label = |s: &str| -> Option<&'static str> {
        match s {
            "ml" | "milliliter" | "milliliters" | "millilitre" | "millilitres" => Some("ml"),
            "l" | "liter" | "liters" | "litre" | "litres" => Some("L"),
            "dl" | "deciliter" | "deciliters" => Some("dl"),
            "cup" | "cups" => Some("cups"),
            "tbsp" | "tablespoon" | "tablespoons" => Some("tbsp"),
            "tsp" | "teaspoon" | "teaspoons" => Some("tsp"),
            "fl_oz" | "floz" | "fluid_ounce" | "fluid_ounces" => Some("fl oz"),
            _ => None,
        }
    };
    if let (Some(fm), Some(tm), Some(lbl)) = (to_ml(&f), to_ml(&t), vol_label(&t)) {
        return Ok(((value * fm) / tm, lbl));
    }

    anyhow::bail!("Cannot convert from '{from}' to '{to}'")
}

pub struct BluetoothControlTool;
impl Tool for BluetoothControlTool {
    fn spec(&self) -> Value {
        json!({
            "name": "bluetooth_control",
            "description": "List paired Bluetooth devices, connect/disconnect speakers or headphones, or enable/disable A2DP Bluetooth speaker sink mode.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["devices", "connect", "disconnect", "sink_on", "sink_off"]
                    },
                    "device": {
                        "type": "string",
                        "description": "Device name or MAC address for connect/disconnect"
                    }
                },
                "required": ["action"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let action = input.get("action").and_then(Value::as_str).unwrap_or("");
            let dev = input.get("device").and_then(Value::as_str);
            match action {
                "devices" => {
                    let devs = bluetooth::devices().await?;
                    if devs.is_empty() {
                        Ok("No paired Bluetooth devices found.".into())
                    } else {
                        Ok(devs
                            .into_iter()
                            .map(|d| {
                                format!(
                                    "{} ({}){}",
                                    d.name,
                                    d.mac,
                                    if d.connected { " [connected]" } else { "" }
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("\n"))
                    }
                }
                "connect" => {
                    let target =
                        dev.ok_or_else(|| anyhow::anyhow!("device is required for connect"))?;
                    bluetooth::connect(&ctx.bus, target).await
                }
                "disconnect" => bluetooth::disconnect(&ctx.bus, dev).await,
                "sink_on" => bluetooth::sink_mode(&ctx.bus, true).await,
                "sink_off" => bluetooth::sink_mode(&ctx.bus, false).await,
                other => anyhow::bail!("Unknown bluetooth_control action '{other}'"),
            }
        })
    }
}

pub struct DexaPcLinkTool;
impl Tool for DexaPcLinkTool {
    fn spec(&self) -> Value {
        json!({
            "name": "dexa_pc_link",
            "description": "Send commands to Dexa on the user's PC (open email on PC, play/send current song on PC, or list PC music playlists).",
            "input_schema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["open_email", "play_on_pc", "list_playlists"]
                    },
                    "query": {
                        "type": "string",
                        "description": "Optional song/playlist query or email search filter"
                    }
                },
                "required": ["action"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let state = services::state_or_init(&ctx);
            let link = DexaLinkClient::from_config(&ctx.config);
            let action = input.get("action").and_then(Value::as_str).unwrap_or("");
            let query = input.get("query").and_then(Value::as_str);
            match action {
                "open_email" => link.open_email(query).await,
                "play_on_pc" => {
                    let (cur, _) = state.music.current_track_and_lyrics();
                    let q = query
                        .filter(|s| !s.trim().is_empty())
                        .map(str::to_string)
                        .or_else(|| cur.as_ref().map(|t| format!("{} {}", t.title, t.artist)))
                        .unwrap_or_default();
                    link.play_on_pc(&q, cur.as_ref()).await
                }
                "list_playlists" => {
                    let pls = link.list_playlists().await?;
                    if pls.is_empty() {
                        Ok("No playlists returned from your PC.".into())
                    } else {
                        Ok(pls
                            .into_iter()
                            .map(|p| p.name)
                            .collect::<Vec<_>>()
                            .join(", "))
                    }
                }
                other => anyhow::bail!("Unknown dexa_pc_link action '{other}'"),
            }
        })
    }
}

pub struct DeviceSettingsTool;
impl Tool for DeviceSettingsTool {
    fn spec(&self) -> Value {
        json!({
            "name": "device_settings",
            "description": "Read or update Dexa HomePod settings: 12/24h clock, Celsius/Fahrenheit, weather city (auto-geocoded), screen brightness, wallpaper dim, night mode, opt-in auto night mode schedule, or display mode.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "get": { "type": "boolean", "description": "If true, return current settings without modifying" },
                    "use_24h": { "type": "boolean" },
                    "fahrenheit": { "type": "boolean" },
                    "city": { "type": "string" },
                    "brightness": { "type": "number", "minimum": 0.05, "maximum": 1.0 },
                    "wallpaper_dim": { "type": "number", "minimum": 0.0, "maximum": 0.9 },
                    "night_mode": { "type": "boolean" },
                    "auto_night_mode": { "type": "boolean", "description": "Enable/disable automatic scheduled night mode (defaults to false)" },
                    "night_start_hour": { "type": "integer", "minimum": 0, "maximum": 23 },
                    "night_end_hour": { "type": "integer", "minimum": 0, "maximum": 23 },
                    "display_mode": { "type": "string", "enum": ["off", "touch_wake", "always_on"] }
                },
                "required": []
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let state = services::state_or_init(&ctx);
            if input.get("get").and_then(Value::as_bool).unwrap_or(false) {
                let s = state.settings.snapshot();
                return Ok(format!(
                    "City: {} ({:.2}, {:.2}), Units: {}, Clock: {}, Brightness: {:.0}%, Dim: {:.0}%, Night mode: {}, Auto night mode: {} ({:02}:00-{:02}:00), Display: {:?}, EQ: {}",
                    s.ui.city, s.ui.lat, s.ui.lon,
                    if s.ui.fahrenheit { "°F" } else { "°C" },
                    if s.ui.use_24h { "24h" } else { "12h" },
                    s.ui.brightness * 100.0, s.ui.wallpaper_dim * 100.0,
                    s.night_mode, s.auto_night_mode, s.night_start_hour, s.night_end_hour,
                    s.display_mode, s.eq_preset
                ));
            }

            if let Some(nm) = input.get("night_mode").and_then(Value::as_bool) {
                state.music.set_night_mode(nm);
                state.settings.set_night_mode(nm)?;
            }
            let auto_nm = input.get("auto_night_mode").and_then(Value::as_bool);
            let n_start = input
                .get("night_start_hour")
                .and_then(Value::as_u64)
                .map(|h| h as u8);
            let n_end = input
                .get("night_end_hour")
                .and_then(Value::as_u64)
                .map(|h| h as u8);
            if auto_nm.is_some() || n_start.is_some() || n_end.is_some() {
                state
                    .settings
                    .set_auto_night_mode(auto_nm, n_start, n_end)?;
            }
            if let Some(dm) = input.get("display_mode").and_then(Value::as_str) {
                let mode = match dm {
                    "off" => DisplayMode::Off,
                    "always_on" => DisplayMode::AlwaysOn,
                    _ => DisplayMode::TouchWake,
                };
                state.settings.set_display_mode(mode)?;
            }

            let use_24h = input.get("use_24h").and_then(Value::as_bool);
            let fahrenheit = input.get("fahrenheit").and_then(Value::as_bool);
            let city = input.get("city").and_then(Value::as_str);
            let brightness = input
                .get("brightness")
                .and_then(Value::as_f64)
                .map(|v| v as f32);
            let wallpaper_dim = input
                .get("wallpaper_dim")
                .and_then(Value::as_f64)
                .map(|v| v as f32);

            if use_24h.is_some()
                || fahrenheit.is_some()
                || city.is_some()
                || brightness.is_some()
                || wallpaper_dim.is_some()
            {
                let ui = state
                    .settings
                    .update_ui(use_24h, fahrenheit, city, brightness, wallpaper_dim)
                    .await?;
                return Ok(format!(
                    "Updated settings: {} ({}), {}, brightness {:.0}%.",
                    ui.city,
                    if ui.fahrenheit { "°F" } else { "°C" },
                    if ui.use_24h { "24h" } else { "12h" },
                    ui.brightness * 100.0
                ));
            }

            Ok("Settings updated.".into())
        })
    }
}

pub struct ShowCaptionTool;
impl Tool for ShowCaptionTool {
    fn spec(&self) -> Value {
        json!({
            "name": "show_caption",
            "description": "Display live translator or language tutor captions on the Dexa HomePod screen.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "original": { "type": "string", "description": "Original spoken text" },
                    "translated": { "type": "string", "description": "Translated or corrected text" }
                },
                "required": ["original", "translated"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let state = services::state_or_init(&ctx);
            let orig = input.get("original").and_then(Value::as_str).unwrap_or("");
            let trans = input
                .get("translated")
                .and_then(Value::as_str)
                .unwrap_or("");
            state.modes.show_caption(orig, trans);
            Ok("Caption displayed.".into())
        })
    }
}

pub struct SystemStatusTool;
impl Tool for SystemStatusTool {
    fn spec(&self) -> Value {
        json!({
            "name": "system_status",
            "description": "Read Raspberry Pi system health metrics: CPU temperature, process RSS memory, Wi-Fi signal strength, free disk space, load average, and uptime.",
            "input_schema": {
                "type": "object",
                "properties": {},
                "required": []
            }
        })
    }

    fn call(&self, ctx: ToolCtx, _input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let state = services::state_or_init(&ctx);
            let st = health::read_system_status(&state.data_dir);
            Ok(health::format_system_status(&st))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_cooking_and_weather_units() {
        let (f, u) = convert_unit_value(180.0, "°C", "°F").unwrap();
        assert!((f - 356.0).abs() < 1e-4 && u == "°F");
        let (c, u) = convert_unit_value(32.0, "F", "C").unwrap();
        assert!((c - 0.0).abs() < 1e-4 && u == "°C");
        let (oz, u) = convert_unit_value(283.495, "g", "oz").unwrap();
        assert!((oz - 10.0).abs() < 1e-2 && u == "oz");
        let (ml, u) = convert_unit_value(1.5, "cups", "ml").unwrap();
        assert!((ml - 360.0).abs() < 1e-4 && u == "ml");
    }
}
