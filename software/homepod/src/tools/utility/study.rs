//! Voice tools: flashcard decks and quizzes.

use super::text;
use chrono::Local;
use serde_json::{json, Value};

use crate::services;
use crate::services::study;
use crate::tools::async_trait_shim::BoxFuture;
use crate::tools::{Tool, ToolCtx};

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
                        .filter(|c| c.next_due.is_none_or(|t| t <= now))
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
