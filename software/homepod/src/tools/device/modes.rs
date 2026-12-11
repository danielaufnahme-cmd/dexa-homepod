//! Voice tools that switch the translator mode and the sound guard.

use serde_json::{json, Value};

use crate::services;
use crate::tools::async_trait_shim::BoxFuture;
use crate::tools::{Tool, ToolCtx};

pub struct TranslatorModeTool;
impl Tool for TranslatorModeTool {
    fn spec(&self) -> Value {
        json!({
            "name": "translator_mode",
            "description": "Enable/disable Live Translator mode.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "mode": {
                        "type": "string",
                        "enum": ["translator", "off"]
                    },
                    "source_lang": { "type": "string", "description": "Source language for translator (or 'auto')" },
                    "target_lang": { "type": "string", "description": "Target language for translator" }
                },
                "required": ["mode"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let state = services::state_or_init(&ctx);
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
                "off" => {
                    state.modes.set_translator(false, None, None)?;
                    Ok("Translator turned off.".into())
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
            "description": "Enable or disable Home Sound Guard (listens for smoke alarm, glass breaking, dog barking, baby crying and raises an alert).",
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
