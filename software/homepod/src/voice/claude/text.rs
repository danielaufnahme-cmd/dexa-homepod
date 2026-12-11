//! Helpers that pull plain text out of Claude responses and message lists.

use super::MESSAGES_URL;
use anyhow::Context;
use anyhow::Result;
use serde_json::{json, Value};

use crate::config::Config;
use crate::voice::VoiceConfig;

/// One plain question to Claude, answered as text in one piece (no tools, no history, no speech).
pub async fn simple_text(
    http: &reqwest::Client,
    config: &Config,
    vcfg: &VoiceConfig,
    system: &str,
    user: &str,
    max_tokens: u32,
) -> Result<String> {
    messages_text(
        http,
        config,
        vcfg,
        json!(system),
        json!([{ "role": "user", "content": user }]),
        max_tokens,
    )
    .await
}

/// A Messages API call with a ready `system` (a string, or text blocks that may carry `cache_control`) and
/// `messages` (earlier turns allowed), answered as text in one piece (no tools, no speech).
pub async fn messages_text(
    http: &reqwest::Client,
    config: &Config,
    vcfg: &VoiceConfig,
    system: Value,
    messages: Value,
    max_tokens: u32,
) -> Result<String> {
    let api_key = config
        .secret("ANTHROPIC_API_KEY")
        .context("ANTHROPIC_API_KEY not configured")?;
    let model = if vcfg.claude_model.trim().is_empty() {
        VoiceConfig::default_claude_model()
    } else {
        vcfg.claude_model.trim()
    };
    let body = json!({
        "model": model,
        "max_tokens": max_tokens,
        "system": system,
        "messages": messages
    });
    let resp = http
        .post(MESSAGES_URL)
        .header("x-api-key", &api_key)
        .header("anthropic-version", "2023-06-01")
        .json(&body)
        .send()
        .await
        .context("Claude request")?;
    let status = resp.status();
    if !status.is_success() {
        anyhow::bail!(
            "Claude HTTP {status}: {}",
            resp.text().await.unwrap_or_default()
        );
    }
    let v: Value = resp.json().await.context("parse Claude answer")?;
    Ok(text_of_message(&v))
}

/// All text blocks of a Messages API answer, joined.
pub fn text_of_message(v: &Value) -> String {
    v.get("content")
        .and_then(Value::as_array)
        .map(|blocks| {
            blocks
                .iter()
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default()
        .trim()
        .to_owned()
}
