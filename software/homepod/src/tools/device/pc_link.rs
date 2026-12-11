//! Voice tool: talk to the Dexa PC link.

use serde_json::{json, Value};

use crate::services;
use crate::services::dexa_link::DexaLinkClient;
use crate::tools::async_trait_shim::BoxFuture;
use crate::tools::{Tool, ToolCtx};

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
                    let cur = state.music.current_track();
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
