//! Voice tools: search and read the latest recorded meetings.

use serde_json::{json, Value};

use crate::services;
use crate::tools::async_trait_shim::BoxFuture;
use crate::tools::{Tool, ToolCtx};

pub struct MeetingsSearchTool;
impl Tool for MeetingsSearchTool {
    fn spec(&self) -> Value {
        json!({
            "name": "meetings_search",
            "description": "Search the saved meeting and conversation recordings (summaries and speaker-tagged transcripts) for what was said. Use for questions like 'What did my father say about the deadline last week?'. Read-only. Returns matching summaries with transcript excerpts; answer only from them.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Key words to look for: names, topics (e.g. 'Dad deadline offer')" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 5, "description": "How many meetings to return (default 3)" }
                },
                "required": ["query"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            crate::services::lock::ensure(crate::services::lock::Area::Meetings)?;
            let state = services::state_or_init(&ctx);
            let query = input.get("query").and_then(Value::as_str).unwrap_or("");
            let limit = input
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(3)
                .clamp(1, 5) as usize;
            Ok(services::meetings::search_text(
                &state.meetings,
                query,
                limit,
            ))
        })
    }
}

pub struct MeetingsLatestTool;
impl Tool for MeetingsLatestTool {
    fn spec(&self) -> Value {
        json!({
            "name": "meetings_latest",
            "description": "Read the newest saved meeting summary (title, key points, decisions, action items) and the start of its transcript. Read-only.",
            "input_schema": { "type": "object", "properties": {}, "required": [] }
        })
    }

    fn call(&self, ctx: ToolCtx, _input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            crate::services::lock::ensure(crate::services::lock::Area::Meetings)?;
            let state = services::state_or_init(&ctx);
            Ok(services::meetings::latest_text(&state.meetings))
        })
    }
}
