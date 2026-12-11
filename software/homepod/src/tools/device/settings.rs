//! Voice tool: change device settings (volume, units, clock format, night mode, ...).

use serde_json::{json, Value};

use crate::bus::DisplayMode;
use crate::services;
use crate::tools::async_trait_shim::BoxFuture;
use crate::tools::{Tool, ToolCtx};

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
