//! Voice tool: voice notes.

use serde_json::{json, Value};

use crate::services;
use crate::services::lists;
use crate::tools::async_trait_shim::BoxFuture;
use crate::tools::{Tool, ToolCtx};

pub struct VoiceNotesTool;
impl Tool for VoiceNotesTool {
    fn spec(&self) -> Value {
        json!({
            "name": "voice_notes",
            "description": "Save, list, delete, or optionally export quick local-first voice notes.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["add", "list", "delete", "export"]
                    },
                    "text": { "type": "string", "description": "Note content when action is add" },
                    "id": { "type": "integer", "description": "Note ID when action is delete" },
                    "destination": {
                        "type": "string",
                        "enum": ["pc"],
                        "description": "Optional export target when action is export"
                    }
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
                "add" => {
                    let text = input.get("text").and_then(Value::as_str).unwrap_or("");
                    let note = state.lists.add_note(text)?;
                    Ok(format!("Saved note [{}]: {}", note.id, note.text))
                }
                "list" => Ok(state.lists.format_notes()),
                "delete" => {
                    let id = input
                        .get("id")
                        .and_then(Value::as_u64)
                        .ok_or_else(|| anyhow::anyhow!("id is required to delete a note"))?;
                    if state.lists.delete_note(id)? {
                        Ok(format!("Deleted note #{id}."))
                    } else {
                        Ok(format!("No note found with id #{id}."))
                    }
                }
                "export" => {
                    let body = state.lists.format_notes();
                    let dest = input.get("destination").and_then(Value::as_str);
                    lists::export_text(
                        &ctx.config,
                        dest,
                        "export_voice_notes",
                        "Voice Notes",
                        &body,
                    )
                    .await
                }
                other => anyhow::bail!("Unknown voice_notes action '{other}'"),
            }
        })
    }
}
