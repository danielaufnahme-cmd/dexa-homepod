//! Voice tool: the spoken morning briefing.

use serde_json::{json, Value};

use crate::services;
use crate::tools::async_trait_shim::BoxFuture;
use crate::tools::{Tool, ToolCtx};

pub struct MorningBriefingTool;
impl Tool for MorningBriefingTool {
    fn spec(&self) -> Value {
        json!({
            "name": "morning_briefing",
            "description": "Run and speak the morning briefing (weather forecast, today's calendar events, top news headlines, and optionally start morning music).",
            "input_schema": {
                "type": "object",
                "properties": {
                    "start_music": {
                        "type": "boolean",
                        "description": "Whether to start morning music after the briefing"
                    }
                },
                "required": []
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let state = services::state_or_init(&ctx);
            let start_music = input
                .get("start_music")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            services::briefing::run_morning_briefing(&state, start_music).await
        })
    }
}
