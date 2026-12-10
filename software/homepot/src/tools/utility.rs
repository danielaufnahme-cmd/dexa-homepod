//! Everyday utility tools: parcels (#U2), trips (#U4) and the flashcard quiz (#U10).

use chrono::Local;
use serde_json::{json, Value};

use crate::services::{self, packages, study, travel};
use crate::tools::productivity::parse_local_iso;
use crate::tools::{async_trait_shim::BoxFuture, Tool, ToolCtx};

fn text<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

// ------------------------------------------------------------------ #U2 parcels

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

// ------------------------------------------------------------------ #U4 trips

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

// ------------------------------------------------------------------ #U10 flashcards

pub struct StudyMakeFlashcardsTool;
impl Tool for StudyMakeFlashcardsTool {
    fn spec(&self) -> Value {
        json!({
            "name": "study_make_flashcards",
            "description": "Take a camera picture of the study material in front of the device and make a flashcard deck from it ('make flashcards from this'). The result is announced when it is ready.",
            "input_schema": { "type": "object", "properties": {}, "required": [] }
        })
    }

    fn call(&self, ctx: ToolCtx, _input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            study::spawn_make_deck(&services::state_or_init(&ctx), None);
            Ok("Taking the picture and making flashcards now. Tell the user it takes a moment; the device announces the deck itself when it is ready.".into())
        })
    }
}

pub struct StudyListDecksTool;
impl Tool for StudyListDecksTool {
    fn spec(&self) -> Value {
        json!({
            "name": "study_list_decks",
            "description": "List the saved flashcard decks with their card counts and how many cards are due.",
            "input_schema": { "type": "object", "properties": {}, "required": [] }
        })
    }

    fn call(&self, ctx: ToolCtx, _input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let decks = services::state_or_init(&ctx).study.list();
            if decks.is_empty() {
                return Ok("There are no flashcard decks yet. Say 'make flashcards from this' with study material in front of the camera.".into());
            }
            let now = Local::now();
            Ok(decks
                .iter()
                .map(|d| {
                    let due = d
                        .cards
                        .iter()
                        .filter(|c| c.next_due.map_or(true, |t| t <= now))
                        .count();
                    format!(
                        "{} ({}): {} cards, {} due",
                        d.title,
                        d.language,
                        d.cards.len(),
                        due
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"))
        })
    }
}

pub struct StudyQuizStartTool;
impl Tool for StudyQuizStartTool {
    fn spec(&self) -> Value {
        json!({
            "name": "study_quiz_start",
            "description": "Start a flashcard quiz ('quiz me on Spanish'). Missed and due cards come first. The question is shown on screen; ask it aloud, then pass the user's spoken answer to study_answer.",
            "input_schema": {
                "type": "object",
                "properties": { "deck": { "type": "string", "description": "Deck title or part of it. Empty = the newest deck." } },
                "required": []
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let st = services::state_or_init(&ctx);
            let (title, question) = st
                .study
                .start(text(&input, "deck").unwrap_or(""), Local::now())?;
            Ok(format!(
                "Quiz on '{title}' started. Ask exactly this question and nothing else: {question}"
            ))
        })
    }
}

pub struct StudyAnswerTool;
impl Tool for StudyAnswerTool {
    fn spec(&self) -> Value {
        json!({
            "name": "study_answer",
            "description": "During a flashcard quiz: grade what the user just said as the answer to the card on screen (action 'answer'), skip the card ('skip', counts as missed), or end the quiz ('stop'). Never grade the answer yourself.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["answer", "skip", "stop"] },
                    "answer": { "type": "string", "description": "The user's spoken answer, word for word" }
                },
                "required": []
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let st = services::state_or_init(&ctx);
            let result = match input
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("answer")
            {
                "stop" => {
                    st.study.close();
                    return Ok("Quiz ended.".into());
                }
                "skip" => st.study.record(study::Grade::Wrong, "", Local::now())?,
                _ => {
                    let said = text(&input, "answer")
                        .ok_or_else(|| anyhow::anyhow!("answer is required"))?;
                    study::answer(&st, said).await?
                }
            };
            // The flipped card stays up for a moment, then the next question (or the end) follows.
            let st2 = st.clone();
            st.rt.spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(4)).await;
                st2.study.next();
            });
            let verdict = match result.grade {
                study::Grade::Correct => "Correct",
                study::Grade::Partial => "Partly right",
                study::Grade::Wrong => "Not right",
            };
            let mut out = format!("{verdict}. The answer on the card: {}.", result.expected);
            if !result.feedback.is_empty() {
                out.push_str(&format!(" Feedback: {}", result.feedback));
            }
            match result.next_question {
                Some(q) => out.push_str(&format!(
                    "\nSay the verdict in a few words, then ask exactly this next question: {q}"
                )),
                None => out.push_str(&format!(
                    "\nThat was the last card: {} of {} right. Tell the user the score.",
                    result.correct, result.asked
                )),
            }
            Ok(out)
        })
    }
}
