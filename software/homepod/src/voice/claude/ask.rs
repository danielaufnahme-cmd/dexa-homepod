//! Text turns: ask Claude with tools, with the per-turn policy, streaming sentences to the speaker.

use super::{is_calendar_tool, MAX_TOOL_ROUNDS, MESSAGES_URL};
use anyhow::Context;
use futures_util::StreamExt;
use std::sync::Arc;

use anyhow::Result;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::bus::Bus;
use crate::config::Config;
use crate::tools;
use crate::tools::{Tool, ToolCtx};
use crate::voice::VoiceConfig;

use super::history::{ChatMessage, ConversationHistory};
use super::prompt::{select_model, BASE_SYSTEM_PROMPT};
use super::stream::SseState;

/// Run a streaming Claude turn (including up to `MAX_TOOL_ROUNDS` tool executions) and send
/// sentence chunks over `sentence_tx` as they arrive.
#[allow(clippy::too_many_arguments)]
pub async fn ask_with_tools(
    http: &reqwest::Client,
    config: &Config,
    vcfg: &VoiceConfig,
    tool_ctx: &ToolCtx,
    history: &mut ConversationHistory,
    user_text: &str,
    sentence_tx: mpsc::Sender<String>,
    bus: &Bus,
) -> Result<String> {
    ask_with_tools_policy(
        http,
        config,
        vcfg,
        tool_ctx,
        history,
        user_text,
        sentence_tx,
        bus,
        &TurnPolicy::ROOM,
    )
    .await
}

/// Which tools a turn may use, and what the assistant is told about its channel.
pub struct TurnPolicy {
    /// Tool names offered to Claude (and allowed to run). Others are not even listed.
    pub allow_tool: fn(&str) -> bool,
    /// Extra system prompt text ("" = none).
    pub system_note: &'static str,
}

impl TurnPolicy {
    /// The device itself (the room): every tool, with the gates each tool enforces.
    pub const ROOM: TurnPolicy = TurnPolicy {
        allow_tool: |_| true,
        system_note: "",
    };
}

/// [`ask_with_tools`] under a channel policy (e.g. a Matrix call may only use read-only tools).
#[allow(clippy::too_many_arguments)]
pub async fn ask_with_tools_policy(
    http: &reqwest::Client,
    config: &Config,
    vcfg: &VoiceConfig,
    tool_ctx: &ToolCtx,
    history: &mut ConversationHistory,
    user_text: &str,
    sentence_tx: mpsc::Sender<String>,
    bus: &Bus,
    policy: &TurnPolicy,
) -> Result<String> {
    let api_key = config
        .secret("ANTHROPIC_API_KEY")
        .context("ANTHROPIC_API_KEY missing in secrets.toml or environment")?;

    let extra_ctx = tools::system_context(tool_ctx).await;
    let mut system_prompt = if extra_ctx.trim().is_empty() {
        BASE_SYSTEM_PROMPT.to_owned()
    } else {
        format!("{BASE_SYSTEM_PROMPT}\n\nCurrent context:\n{extra_ctx}")
    };
    if !policy.system_note.is_empty() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(policy.system_note);
    }

    let all_tools: Vec<Arc<dyn Tool>> = tools::all()
        .into_iter()
        .filter(|t| {
            t.spec()
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(policy.allow_tool)
        })
        .collect();
    let tool_specs: Vec<Value> = all_tools.iter().map(|t| t.spec()).collect();

    let mut working: Vec<ChatMessage> = history.messages().to_vec();
    working.push(ChatMessage {
        role: "user".into(),
        content: Value::String(user_text.to_owned()),
    });

    let mut final_spoken = String::new();
    let mut used_calendar_tool = false;

    for round in 0..MAX_TOOL_ROUNDS {
        let model = select_model(vcfg, user_text, used_calendar_tool);
        let mut body = json!({
            "model": model,
            "max_tokens": 512,
            "system": system_prompt,
            "messages": working,
            "stream": true,
        });
        if !tool_specs.is_empty() {
            body["tools"] = Value::Array(tool_specs.clone());
        }

        let resp = http
            .post(MESSAGES_URL)
            .header("x-api-key", &api_key)
            .header("anthropic-version", "2023-06-01")
            .header("content-type", "application/json")
            .json(&body)
            .send()
            .await
            .context("send Claude API request")?;

        let status = resp.status();
        if !status.is_success() {
            let err = resp.text().await.unwrap_or_default();
            anyhow::bail!("Claude API failed ({status}): {err}");
        }

        let mut sse = SseState::default();
        let mut line_buf = String::new();
        let mut stream = resp.bytes_stream();

        while let Some(chunk_res) = stream.next().await {
            let bytes = chunk_res.context("read Claude SSE stream")?;
            line_buf.push_str(&String::from_utf8_lossy(&bytes));
            while let Some(nl) = line_buf.find('\n') {
                let line = line_buf[..nl].trim_end_matches('\r').to_owned();
                line_buf.drain(..=nl);
                if let Some(data) = line.strip_prefix("data:") {
                    let payload = data.trim();
                    if payload != "[DONE]" && !payload.is_empty() {
                        sse.handle_event(payload, &sentence_tx, bus)?;
                    }
                }
            }
        }
        sse.flush_sentence_tail(&sentence_tx, bus);

        let (assistant_content, tool_calls, stop_reason, round_text) = sse.into_assistant_blocks();
        if !round_text.is_empty() {
            if !final_spoken.is_empty() {
                final_spoken.push(' ');
            }
            final_spoken.push_str(&round_text);
        }

        if stop_reason != "tool_use" || tool_calls.is_empty() || round + 1 >= MAX_TOOL_ROUNDS {
            break;
        }

        working.push(ChatMessage {
            role: "assistant".into(),
            content: Value::Array(assistant_content),
        });

        let mut results = Vec::with_capacity(tool_calls.len());
        for (id, name, input) in tool_calls {
            if is_calendar_tool(&name) {
                used_calendar_tool = true;
            }
            let tool = all_tools
                .iter()
                .find(|t| t.spec().get("name").and_then(Value::as_str) == Some(name.as_str()));
            let (content, is_error) = match tool {
                // Privacy lock: tools of protected areas refuse while it is closed.
                Some(_) if crate::services::lock::tool_area(&name, &input).is_some_and(|a| !crate::services::lock::allowed(a)) => {
                    ("The privacy lock is closed. Ask the user to unlock Dexa with Face ID or their PIN.".to_owned(), true)
                }
                Some(t) => match t.call(tool_ctx.clone(), input).await {
                    Ok(out) => (out, false),
                    Err(e) => (format!("tool error: {e}"), true),
                },
                None => (format!("unknown tool: {name}"), true),
            };
            results.push(json!({
                "type": "tool_result",
                "tool_use_id": id,
                "content": content,
                "is_error": is_error,
            }));
        }
        working.push(ChatMessage {
            role: "user".into(),
            content: Value::Array(results),
        });
    }

    history.push_turn(user_text, &final_spoken);
    Ok(final_spoken)
}

/// Convenience wrapper around [`ask_with_tools`] using an explicit default model override.
#[allow(clippy::too_many_arguments, dead_code)]
pub async fn ask(
    http: &reqwest::Client,
    config: &Config,
    model: &str,
    tool_ctx: &ToolCtx,
    history: &mut ConversationHistory,
    user_text: &str,
    sentence_tx: mpsc::Sender<String>,
    bus: &Bus,
) -> Result<String> {
    let vcfg = VoiceConfig {
        claude_model: model.to_owned(),
        ..VoiceConfig::default()
    };
    ask_with_tools(
        http,
        config,
        &vcfg,
        tool_ctx,
        history,
        user_text,
        sentence_tx,
        bus,
    )
    .await
}
