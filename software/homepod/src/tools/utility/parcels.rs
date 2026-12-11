//! Voice tools: track parcels and list tracked parcels.

use super::text;
use serde_json::{json, Value};

use crate::services;
use crate::services::packages;
use crate::tools::async_trait_shim::BoxFuture;
use crate::tools::{Tool, ToolCtx};

pub struct PackageTrackTool;
impl Tool for PackageTrackTool {
    fn spec(&self) -> Value {
        json!({
            "name": "package_track",
            "description": "Track a parcel by hand, change it, or stop tracking it. Parcels from shipping emails are added automatically; use package_list to see them.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["add", "update", "remove"] },
                    "tracking": { "type": "string", "description": "Tracking number (needed for add)" },
                    "carrier": { "type": "string", "description": "AliExpress, Amazon, Correos, DHL, UPS, NKON, GLS or another name. Optional: guessed from the number." },
                    "label": { "type": "string", "description": "What is in the parcel, e.g. 'Raspberry Pi 5'" },
                    "status": { "type": "string", "enum": ["ordered", "shipped", "in_transit", "out_for_delivery", "delivered", "exception"] },
                    "id": { "type": "integer", "description": "Parcel id from package_list (needed for update and remove)" }
                },
                "required": ["action"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let st = services::state_or_init(&ctx);
            let status = match text(&input, "status") {
                Some(raw) => Some(
                    packages::parse_status(raw)
                        .ok_or_else(|| anyhow::anyhow!("Unknown status '{raw}'"))?,
                ),
                None => None,
            };
            let id = input.get("id").and_then(Value::as_u64);
            match input.get("action").and_then(Value::as_str).unwrap_or("") {
                "add" => {
                    let tracking = text(&input, "tracking")
                        .ok_or_else(|| anyhow::anyhow!("tracking is required"))?;
                    let (item, is_new) = st.packages.upsert(
                        text(&input, "carrier").unwrap_or(""),
                        tracking,
                        text(&input, "label").unwrap_or(""),
                        status,
                        "manual",
                    )?;
                    Ok(format!(
                        "{} parcel #{}: {} ({} {}), {}.",
                        if is_new {
                            "Now tracking"
                        } else {
                            "Already tracking"
                        },
                        item.id,
                        item.label,
                        item.carrier,
                        item.tracking,
                        item.status.text()
                    ))
                }
                "update" => {
                    let id = id.ok_or_else(|| anyhow::anyhow!("id is required"))?;
                    match st.packages.edit(
                        id,
                        text(&input, "label"),
                        text(&input, "carrier"),
                        status,
                    )? {
                        Some(item) => Ok(format!(
                            "Parcel #{}: {} ({}), {}.",
                            item.id,
                            item.label,
                            item.carrier,
                            item.status.text()
                        )),
                        None => Ok(format!("No parcel with id #{id}.")),
                    }
                }
                "remove" => {
                    let id = id.ok_or_else(|| anyhow::anyhow!("id is required"))?;
                    Ok(if st.packages.remove(id)? {
                        format!("Stopped tracking parcel #{id}.")
                    } else {
                        format!("No parcel with id #{id}.")
                    })
                }
                other => anyhow::bail!("Unknown package_track action '{other}'"),
            }
        })
    }
}

pub struct PackageListTool;
impl Tool for PackageListTool {
    fn spec(&self) -> Value {
        json!({
            "name": "package_list",
            "description": "List the tracked parcels and deliveries with carrier, tracking number and status ('where is my package', 'what arrives today').",
            "input_schema": { "type": "object", "properties": {}, "required": [] }
        })
    }

    fn call(&self, ctx: ToolCtx, _input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            Ok(packages::spoken_list(
                &services::state_or_init(&ctx).packages.list(),
            ))
        })
    }
}
