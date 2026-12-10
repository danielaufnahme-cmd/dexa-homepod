//! Assistant tool `hardware_health`: "how is the device doing?" (the last problems, temperature, memory, disk,
//! uptime) and "run the self-test" (the checks that need nobody to press anything; buttons, knob, touch and the
//! speaker tone are done on the Self-test screen: Tools > System).

use std::sync::Arc;

use serde_json::{json, Value};

use crate::services::selftest::{self, RealProbes, Status};
use crate::services::{self, health};
use crate::tools::{async_trait_shim::BoxFuture, Tool, ToolCtx};

pub struct HardwareHealthTool;

impl Tool for HardwareHealthTool {
    fn spec(&self) -> Value {
        json!({
            "name": "hardware_health",
            "description": "How the device is doing. 'report': the last problems (what failed, when, why) plus temperature, memory, disk and uptime. 'self_test': check microphone, radar, camera, battery sensor, temperature and fan, storage and network now (buttons, knob, touch and the speaker are tested on the Self-test screen: Tools, System).",
            "input_schema": { "type": "object", "properties": { "action": { "type": "string", "enum": ["report", "self_test"] } }, "required": ["action"] }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let st = services::state_or_init(&ctx);
            match input.get("action").and_then(Value::as_str).unwrap_or("") {
                "report" => {
                    let dir = st.data_dir.clone();
                    let v =
                        tokio::task::spawn_blocking(move || health::current_view(&dir, 5)).await?;
                    let nums = v
                        .numbers
                        .iter()
                        .map(|(a, b)| format!("{a}: {b}"))
                        .collect::<Vec<_>>()
                        .join(". ");
                    let list = if v.problems.is_empty() {
                        "Nothing has failed.".to_owned()
                    } else {
                        v.problems
                            .iter()
                            .map(|p| format!("{} {}: {}", p.when, p.kind, p.text))
                            .collect::<Vec<_>>()
                            .join("\n")
                    };
                    Ok(format!("{}. {nums}.\n{list}", v.summary))
                }
                "self_test" => {
                    let hardware = crate::gpio::chip().is_some();
                    let probes: Arc<dyn selftest::Probes> =
                        Arc::new(RealProbes::with_hardware(st.clone(), hardware));
                    let results = selftest::run_auto(probes, selftest::CHECK_TIMEOUT).await;
                    let lines: Vec<String> = results
                        .iter()
                        .map(|(id, status, detail)| {
                            let label = selftest::ITEMS
                                .iter()
                                .find(|(i, _, _)| i == id)
                                .map_or(id.as_str(), |(_, l, _)| *l);
                            match status {
                                Status::Ok => format!("{label}: OK, {detail}"),
                                _ => format!("{label}: {}, {detail}", status.word().to_lowercase()),
                            }
                        })
                        .collect();
                    Ok(lines.join("\n"))
                }
                other => anyhow::bail!("Unknown action '{other}'"),
            }
        })
    }
}
