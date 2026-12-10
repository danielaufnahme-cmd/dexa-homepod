//! Assistant tools for the messaging and network services.

use serde_json::{json, Value};

use crate::services::ntfy;
use crate::tools::{async_trait_shim::BoxFuture, Tool, ToolCtx};

/// "Find my phone": a maximum-priority push to the owner's phone (rings through Do Not Disturb in the ntfy app).
pub struct FindPhoneTool;
impl Tool for FindPhoneTool {
    fn spec(&self) -> Value {
        json!({
            "name": "find_my_phone",
            "description": "Ring the owner's phone: sends a maximum-priority push notification to it. Use when the user asks to find, ring or locate their phone.",
            "input_schema": { "type": "object", "properties": {}, "required": [] }
        })
    }

    fn call(&self, _ctx: ToolCtx, _input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            match ntfy::find_phone().await {
                Ok(true) => Ok("Sent. Your phone should ring now.".into()),
                Ok(false) => Ok("I already sent that a moment ago.".into()),
                Err(e) => Ok(format!("I could not ring your phone: {e}")),
            }
        })
    }
}
