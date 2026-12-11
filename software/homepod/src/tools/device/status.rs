//! Voice tools: show a caption on the screen and report system status.

use serde_json::{json, Value};

use crate::services;
use crate::services::health;
use crate::tools::async_trait_shim::BoxFuture;
use crate::tools::{Tool, ToolCtx};

pub struct ShowCaptionTool;
impl Tool for ShowCaptionTool {
    fn spec(&self) -> Value {
        json!({
            "name": "show_caption",
            "description": "Display live translator captions on the Dexa HomePod screen.",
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
