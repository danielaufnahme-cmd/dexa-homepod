//! Voice tools of the Study Hub, for studying at home: open a hub tool, ask "my classes", start a drill, count study time.
//! (At school the hub is used by touch and keyboard; the voice assistant is off during a class recording anyway.)

use serde_json::{json, Value};

use crate::bus::{Command, Event};
use crate::services::{self, lectures, studyhub};
use crate::tools::{async_trait_shim::BoxFuture, Tool, ToolCtx};

fn arg<'a>(input: &'a Value, key: &str) -> &'a str {
    input.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

/// Tool ids the voice assistant may open.
fn tool_ids() -> Vec<String> {
    studyhub::tile_list().into_iter().map(|t| t.id).collect()
}

pub struct StudyHubOpenTool;
impl Tool for StudyHubOpenTool {
    fn spec(&self) -> Value {
        json!({
            "name": "study_hub_open",
            "description": "Open a tool of the Study Hub on the screen: Ask Dexa, Ask My Classes, teach-it-back, mistake journal, mock exam, hints-only homework, oral exam, study planner, pre-sleep recap, notebook to Markdown, diagram, reading companion, essay outliner, citation formatter, subject balance, formula drill, STEM reference, algorithm drill, vocab, speed reader.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "tool": { "type": "string", "enum": tool_ids() },
                    "arg": { "type": "string", "description": "Optional: a question (ask, search), a topic (oral, mock), the problem (socratic), a subject, or the text to read (rsvp)." }
                },
                "required": ["tool"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let tool = arg(&input, "tool").to_owned();
            if !tool_ids().contains(&tool) {
                anyhow::bail!("Unknown Study Hub tool '{tool}'");
            }
            if lectures::recording() {
                return Ok(
                    "A class is being recorded: the Study Hub opens after the class.".into(),
                );
            }
            ctx.bus.emit(Event::WakeScreen);
            ctx.bus.send(Command::HubOpen {
                tool: tool.clone(),
                arg: arg(&input, "arg").to_owned(),
            });
            Ok(format!(
                "Opened {tool} on the screen. Tell the user in one short sentence."
            ))
        })
    }
}

pub struct AskMyClassesTool;
impl Tool for AskMyClassesTool {
    fn spec(&self) -> Value {
        json!({
            "name": "ask_my_classes",
            "description": "Search every saved class note (Cornell notes of the whole year) and return the matching passages, so the question can be answered from what the teachers actually said ('What did my physics teacher say about Kirchhoff's laws?').",
            "input_schema": {
                "type": "object",
                "properties": { "query": { "type": "string", "description": "Keywords or the question" } },
                "required": ["query"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let q = arg(&input, "query").to_owned();
            if q.is_empty() {
                anyhow::bail!("What should I search for?");
            }
            let st = services::state_or_init(&ctx);
            let hits = st.lectures.search(&q, 5);
            if hits.is_empty() {
                return Ok(format!("No saved class note matches \"{q}\". Say so and offer to answer from general knowledge."));
            }
            let mut out = format!(
                "Class notes matching \"{q}\" (answer only from these, name the class and date):\n"
            );
            for h in hits.iter().take(4) {
                let body = st
                    .lectures
                    .note_markdown(&h.note.path)
                    .map(|m| excerpt(&m, 700))
                    .unwrap_or_else(|| h.snippet.clone());
                out.push_str(&format!(
                    "\n[{} {} {}]\n{}\n",
                    h.note.subject, h.note.date, h.note.topic, body
                ));
            }
            Ok(out)
        })
    }
}

/// Plain text of a note's start (headings, text, hints, formulas).
fn excerpt(md: &str, max: usize) -> String {
    services::studyhub_tools::md_to_blocks(md)
        .iter()
        .filter(|b| {
            matches!(
                b.kind.as_str(),
                "text" | "heading" | "callout" | "exam" | "formula"
            )
        })
        .map(|b| b.text.clone())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

pub struct StudyDrillTool;
impl Tool for StudyDrillTool {
    fn spec(&self) -> Value {
        json!({
            "name": "study_drill_start",
            "description": "Start the 2-minute rapid-fire formula and SI-unit drill on the screen (answered with the knob, the keyboard or by touch).",
            "input_schema": { "type": "object", "properties": {}, "required": [] }
        })
    }

    fn call(&self, ctx: ToolCtx, _input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            if lectures::recording() {
                return Ok("A class is being recorded: the drill is not available now.".into());
            }
            ctx.bus.emit(Event::WakeScreen);
            ctx.bus.send(Command::HubOpen {
                tool: "drill".into(),
                arg: String::new(),
            });
            Ok("The drill is on the screen: 2 minutes, turn the knob to pick, press to answer. Say that in one short sentence.".into())
        })
    }
}

pub struct StudyBalanceTool;
impl Tool for StudyBalanceTool {
    fn spec(&self) -> Value {
        json!({
            "name": "study_balance",
            "description": "Radar-verified study time per subject this week. Start or stop counting a subject (counting pauses by itself when the person leaves the desk).",
            "input_schema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["report", "start", "stop"] },
                    "subject": { "type": "string", "description": "Needed for start: Math, Physics, CS, Languages or another subject" }
                },
                "required": ["action"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let st = services::state_or_init(&ctx);
            match arg(&input, "action") {
                "start" => {
                    let subject = arg(&input, "subject");
                    if subject.is_empty() {
                        anyhow::bail!("Which subject?");
                    }
                    ctx.bus.send(Command::HubOpen {
                        tool: "balance".into(),
                        arg: String::new(),
                    });
                    ctx.bus.send(Command::HubChip(format!("start:{subject}")));
                    Ok(format!("Counting study time for {subject}. It pauses when the person leaves the desk."))
                }
                "stop" => {
                    ctx.bus.send(Command::HubOpen {
                        tool: "balance".into(),
                        arg: String::new(),
                    });
                    ctx.bus.send(Command::HubChip("stop".into()));
                    Ok("Stopped counting.".into())
                }
                _ => {
                    let m = st.hub.balance_minutes();
                    Ok(format!(
                        "Study minutes this week: {}.",
                        m.iter()
                            .map(|(s, n)| format!("{s} {n}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ))
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_has_a_valid_spec() {
        let all: Vec<Box<dyn Tool>> = vec![
            Box::new(StudyHubOpenTool),
            Box::new(AskMyClassesTool),
            Box::new(StudyDrillTool),
            Box::new(StudyBalanceTool),
        ];
        let names: Vec<String> = all
            .iter()
            .map(|t| t.spec()["name"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            names,
            [
                "study_hub_open",
                "ask_my_classes",
                "study_drill_start",
                "study_balance"
            ]
        );
        for t in &all {
            let s = t.spec();
            assert!(s["description"].as_str().unwrap().len() > 20);
            assert_eq!(s["input_schema"]["type"], "object");
        }
        let ids = StudyHubOpenTool.spec()["input_schema"]["properties"]["tool"]["enum"]
            .as_array()
            .unwrap()
            .len();
        assert_eq!(ids, 20);
    }

    #[test]
    fn excerpts_are_plain_text() {
        assert_eq!(excerpt("# Title\n> 🔥 Hint\nbody", 100), "Title Hint body");
        assert_eq!(excerpt("abcdef", 3), "abc");
    }
}
