//! Voice tool: remember and recall facts about the household.

use serde_json::{json, Value};

use crate::services;
use crate::tools::async_trait_shim::BoxFuture;
use crate::tools::{Tool, ToolCtx};

pub struct MemoryTool;
impl Tool for MemoryTool {
    fn spec(&self) -> Value {
        json!({
            "name": "memory",
            "description": "Remember, list, search, or forget personal facts about the user (e.g. 'remember I parked on level 3').",
            "input_schema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["remember", "list", "search", "forget"]
                    },
                    "text": { "type": "string", "description": "Fact text to remember" },
                    "query": { "type": "string", "description": "Search keyword" },
                    "id": { "type": "integer", "description": "Fact ID to forget" }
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
                "remember" => {
                    let text = input.get("text").and_then(Value::as_str).unwrap_or("");
                    let f = state.memory.add(text)?;
                    Ok(format!("Remembered [{}]: {}", f.id, f.text))
                }
                "list" => {
                    let facts = state.memory.list();
                    if facts.is_empty() {
                        Ok("No remembered facts yet.".into())
                    } else {
                        Ok(facts
                            .iter()
                            .map(|f| format!("[{}] {}", f.id, f.text))
                            .collect::<Vec<_>>()
                            .join("\n"))
                    }
                }
                "search" => {
                    let q = input.get("query").and_then(Value::as_str).unwrap_or("");
                    let hits = state.memory.search(q);
                    if hits.is_empty() {
                        Ok("No matching facts found.".into())
                    } else {
                        Ok(hits
                            .iter()
                            .map(|f| format!("[{}] {}", f.id, f.text))
                            .collect::<Vec<_>>()
                            .join("\n"))
                    }
                }
                "forget" => {
                    let id = input
                        .get("id")
                        .and_then(Value::as_u64)
                        .ok_or_else(|| anyhow::anyhow!("id is required to forget a fact"))?;
                    if state.memory.delete(id)? {
                        Ok(format!("Forgot fact #{id}."))
                    } else {
                        Ok(format!("No fact found with id #{id}."))
                    }
                }
                other => anyhow::bail!("Unknown memory action '{other}'"),
            }
        })
    }
}
