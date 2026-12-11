//! Voice tool: Bluetooth pairing and connections.

use serde_json::{json, Value};

use crate::services::bluetooth;
use crate::tools::async_trait_shim::BoxFuture;
use crate::tools::{Tool, ToolCtx};

pub struct BluetoothControlTool;
impl Tool for BluetoothControlTool {
    fn spec(&self) -> Value {
        json!({
            "name": "bluetooth_control",
            "description": "List paired Bluetooth devices, connect/disconnect speakers or headphones, or enable/disable A2DP Bluetooth speaker sink mode.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["devices", "connect", "disconnect", "sink_on", "sink_off"]
                    },
                    "device": {
                        "type": "string",
                        "description": "Device name or MAC address for connect/disconnect"
                    }
                },
                "required": ["action"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let action = input.get("action").and_then(Value::as_str).unwrap_or("");
            let dev = input.get("device").and_then(Value::as_str);
            match action {
                "devices" => {
                    let devs = bluetooth::devices().await?;
                    if devs.is_empty() {
                        Ok("No paired Bluetooth devices found.".into())
                    } else {
                        Ok(devs
                            .into_iter()
                            .map(|d| {
                                format!(
                                    "{} ({}){}",
                                    d.name,
                                    d.mac,
                                    if d.connected { " [connected]" } else { "" }
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("\n"))
                    }
                }
                "connect" => {
                    let target =
                        dev.ok_or_else(|| anyhow::anyhow!("device is required for connect"))?;
                    bluetooth::connect(&ctx.bus, target).await
                }
                "disconnect" => bluetooth::disconnect(&ctx.bus, dev).await,
                "sink_on" => bluetooth::sink_mode(&ctx.bus, true).await,
                "sink_off" => bluetooth::sink_mode(&ctx.bus, false).await,
                other => anyhow::bail!("Unknown bluetooth_control action '{other}'"),
            }
        })
    }
}
