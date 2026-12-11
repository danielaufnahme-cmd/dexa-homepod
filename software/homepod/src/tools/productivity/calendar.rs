//! Voice tools: read and write calendar events.

use serde_json::{json, Value};

use crate::services;
use crate::services::calendar;
use crate::services::calendar::CalendarRange;
use crate::tools::async_trait_shim::BoxFuture;
use crate::tools::{Tool, ToolCtx};

pub struct CalendarReadTool;
impl Tool for CalendarReadTool {
    fn spec(&self) -> Value {
        json!({
            "name": "calendar_read",
            "description": "Read upcoming calendar events from the user's ICS/CalDAV calendar for today, tomorrow, or this week.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "range": {
                        "type": "string",
                        "enum": ["today", "tomorrow", "week"],
                        "description": "Time range to fetch"
                    }
                },
                "required": ["range"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let state = services::state_or_init(&ctx);
            let range = match input
                .get("range")
                .and_then(Value::as_str)
                .unwrap_or("today")
            {
                "tomorrow" => CalendarRange::Tomorrow,
                "week" => CalendarRange::Week,
                _ => CalendarRange::Today,
            };
            let events = calendar::fetch_events(&ctx.config, range).await?;
            let use_24h = state.settings.snapshot().ui.use_24h;
            Ok(calendar::format_events(&events, use_24h))
        })
    }
}

pub struct CalendarWriteTool;
impl Tool for CalendarWriteTool {
    fn spec(&self) -> Value {
        json!({
            "name": "calendar_write",
            "description": "Create, update, or delete events on the user's CalDAV calendar.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["create", "update", "delete"]
                    },
                    "uid": {
                        "type": "string",
                        "description": "Event UID (required for update and delete; obtained from calendar_read)"
                    },
                    "title": {
                        "type": "string",
                        "description": "Event title/summary"
                    },
                    "start_iso": {
                        "type": "string",
                        "description": "Start time (RFC3339, YYYY-MM-DDTHH:MM, or YYYY-MM-DD for all-day)"
                    },
                    "end_iso": {
                        "type": "string",
                        "description": "Optional end time (defaults to +1h for timed events or +1d for all-day)"
                    },
                    "location": {
                        "type": "string",
                        "description": "Optional event location"
                    },
                    "description": {
                        "type": "string",
                        "description": "Optional event description/notes"
                    }
                },
                "required": ["action"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let action = input.get("action").and_then(Value::as_str).unwrap_or("");
            match action {
                "create" => {
                    let title = input
                        .get("title")
                        .and_then(Value::as_str)
                        .ok_or_else(|| anyhow::anyhow!("title is required to create an event"))?;
                    let start_iso =
                        input
                            .get("start_iso")
                            .and_then(Value::as_str)
                            .ok_or_else(|| {
                                anyhow::anyhow!("start_iso is required to create an event")
                            })?;
                    let end_iso = input.get("end_iso").and_then(Value::as_str);
                    let location = input.get("location").and_then(Value::as_str).unwrap_or("");
                    let description = input
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let uid = calendar::create_event(
                        &ctx.config,
                        title,
                        start_iso,
                        end_iso,
                        location,
                        description,
                    )
                    .await?;
                    Ok(format!("Created calendar event '{title}' (uid: {uid})."))
                }
                "update" => {
                    let uid = input
                        .get("uid")
                        .and_then(Value::as_str)
                        .ok_or_else(|| anyhow::anyhow!("uid is required to update an event"))?;
                    let title = input.get("title").and_then(Value::as_str);
                    let start_iso = input.get("start_iso").and_then(Value::as_str);
                    let end_iso = input.get("end_iso").and_then(Value::as_str);
                    let location = input.get("location").and_then(Value::as_str);
                    let description = input.get("description").and_then(Value::as_str);
                    let updated_uid = calendar::update_event(
                        &ctx.config,
                        uid,
                        title,
                        start_iso,
                        end_iso,
                        location,
                        description,
                    )
                    .await?;
                    Ok(format!("Updated calendar event (uid: {updated_uid})."))
                }
                "delete" => {
                    let uid = input
                        .get("uid")
                        .and_then(Value::as_str)
                        .ok_or_else(|| anyhow::anyhow!("uid is required to delete an event"))?;
                    let deleted_uid = calendar::delete_event(&ctx.config, uid).await?;
                    Ok(format!("Deleted calendar event (uid: {deleted_uid})."))
                }
                other => anyhow::bail!("Unknown calendar_write action '{other}'"),
            }
        })
    }
}
