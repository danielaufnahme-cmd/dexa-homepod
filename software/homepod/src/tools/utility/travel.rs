//! Voice tools: track a trip and report its status.

use super::text;
use chrono::Local;
use serde_json::{json, Value};

use crate::services;
use crate::services::travel;
use crate::tools::async_trait_shim::BoxFuture;
use crate::tools::productivity::parse_local_iso;
use crate::tools::{Tool, ToolCtx};

pub struct TravelTrackTool;
impl Tool for TravelTrackTool {
    fn spec(&self) -> Value {
        json!({
            "name": "travel_track",
            "description": "Track a flight, train or other trip on the travel board, change it (delay, gate, platform, time), or remove it. Trips from the calendar are added automatically.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["add", "update", "remove"] },
                    "id": { "type": "integer", "description": "Trip id from travel_status (update, remove). Or give code." },
                    "code": { "type": "string", "description": "Flight number like FR1234 or train like ICE 592" },
                    "kind": { "type": "string", "enum": ["flight", "train", "trip"] },
                    "title": { "type": "string" },
                    "origin": { "type": "string" },
                    "destination": { "type": "string" },
                    "depart_iso": { "type": "string", "description": "Scheduled departure (RFC3339 or YYYY-MM-DDTHH:MM, local time). Needed for add." },
                    "terminal": { "type": "string" },
                    "gate": { "type": "string" },
                    "platform": { "type": "string" },
                    "delay_minutes": { "type": "integer", "minimum": 0 },
                    "cancelled": { "type": "boolean" },
                    "travel_minutes": { "type": "integer", "minimum": 0, "description": "Minutes from home to the airport or station for this trip" }
                },
                "required": ["action"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let st = services::state_or_init(&ctx);
            let owned = |key: &str| text(&input, key).map(str::to_owned);
            let code = owned("code");
            let mut patch = travel::TripPatch {
                kind: owned("kind"),
                code: code.clone(),
                title: owned("title"),
                origin: owned("origin"),
                destination: owned("destination"),
                depart: match text(&input, "depart_iso") {
                    Some(iso) => Some(parse_local_iso(iso)?),
                    None => None,
                },
                terminal: owned("terminal"),
                gate: owned("gate"),
                platform: owned("platform"),
                delay_min: input
                    .get("delay_minutes")
                    .and_then(Value::as_i64)
                    .map(|d| d.clamp(0, 24 * 60) as i32),
                cancelled: input.get("cancelled").and_then(Value::as_bool),
                travel_min: input
                    .get("travel_minutes")
                    .and_then(Value::as_u64)
                    .map(|m| m.min(600) as u32),
            };
            let id = input.get("id").and_then(Value::as_u64);
            let now = Local::now();
            let line = |t: &crate::bus::TripItem| travel::spoken_list(std::slice::from_ref(t), now);
            match input.get("action").and_then(Value::as_str).unwrap_or("") {
                "add" => {
                    if let Some(c) = &code {
                        // "fr 1234" → FR1234 / flight; "ice592" → ICE 592 / train.
                        let upper = c.to_uppercase();
                        if let Some(flight) = travel::parse_flight_code(&upper) {
                            patch.code = Some(flight);
                            patch.kind.get_or_insert_with(|| "flight".into());
                        } else if let Some(train) = travel::parse_train_code(c) {
                            patch.code = Some(train);
                            patch.kind.get_or_insert_with(|| "train".into());
                        }
                    }
                    Ok(format!(
                        "Tracking {}",
                        line(&st.travel.add(&patch, "manual", "")?)
                    ))
                }
                "update" => {
                    let Some(trip) = st.travel.find(id, code.as_deref().unwrap_or("")) else {
                        return Ok("No such trip on the board.".into());
                    };
                    patch.code = None; // the code only picked the trip
                    match st.travel.edit(trip.id, &patch)? {
                        Some(t) => Ok(format!("Updated {}", line(&t))),
                        None => Ok("No such trip on the board.".into()),
                    }
                }
                "remove" => {
                    let Some(trip) = st.travel.find(id, code.as_deref().unwrap_or("")) else {
                        return Ok("No such trip on the board.".into());
                    };
                    st.travel.remove(trip.id)?;
                    Ok(format!("Removed trip #{} from the board.", trip.id))
                }
                other => anyhow::bail!("Unknown travel_track action '{other}'"),
            }
        })
    }
}

pub struct TravelStatusTool;
impl Tool for TravelStatusTool {
    fn spec(&self) -> Value {
        json!({
            "name": "travel_status",
            "description": "The travel board: tracked flights, trains and trips with departure time, terminal, gate or platform, delay and when to leave home ('when do I have to leave', 'is my flight on time').",
            "input_schema": { "type": "object", "properties": {}, "required": [] }
        })
    }

    fn call(&self, ctx: ToolCtx, _input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            Ok(travel::spoken_list(
                &services::state_or_init(&ctx).travel.list(),
                Local::now(),
            ))
        })
    }
}
