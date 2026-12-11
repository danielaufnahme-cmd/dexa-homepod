//! Vision turns: ask Claude about a camera image.

use super::MESSAGES_URL;
use anyhow::Context;
use anyhow::Result;
use futures_util::StreamExt;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::bus::Bus;
use crate::config::Config;
use crate::voice::VoiceConfig;

use super::prompt::BASE_SYSTEM_PROMPT;
use super::stream::SseState;
use super::text::text_of_message;

/// Analyze a captured image file with Claude Sonnet Vision and stream spoken sentences to TTS.
pub async fn ask_vision(
    http: &reqwest::Client,
    config: &Config,
    vcfg: &VoiceConfig,
    image_path: &str,
    prompt: &str,
    sentence_tx: mpsc::Sender<String>,
    bus: &Bus,
) -> Result<String> {
    use base64::Engine;

    let api_key = config
        .secret("ANTHROPIC_API_KEY")
        .context("ANTHROPIC_API_KEY not configured")?;

    let bytes = tokio::fs::read(image_path)
        .await
        .with_context(|| format!("read vision image {image_path}"))?;
    let media_type = if image_path.to_lowercase().ends_with(".png") {
        "image/png"
    } else {
        "image/jpeg"
    };
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);

    let model = if vcfg.claude_model.trim().is_empty() {
        VoiceConfig::default_claude_model()
    } else {
        vcfg.claude_model.trim()
    };

    let body = json!({
        "model": model,
        "max_tokens": 350,
        "stream": true,
        "system": BASE_SYSTEM_PROMPT,
        "messages": [{
            "role": "user",
            "content": [
                {
                    "type": "image",
                    "source": {
                        "type": "base64",
                        "media_type": media_type,
                        "data": b64
                    }
                },
                {
                    "type": "text",
                    "text": prompt
                }
            ]
        }]
    });

    let resp = http
        .post(MESSAGES_URL)
        .header("x-api-key", &api_key)
        .header("anthropic-version", "2023-06-01")
        .header("content-type", "application/json")
        .json(&body)
        .send()
        .await
        .context("Claude Vision request")?;

    let status = resp.status();
    if !status.is_success() {
        let err_body = resp.text().await.unwrap_or_default();
        anyhow::bail!("Claude Vision HTTP {status}: {err_body}");
    }

    let mut sse = SseState::default();
    let mut line_buf = String::new();
    let mut stream = resp.bytes_stream();

    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.context("read Claude Vision stream")?;
        line_buf.push_str(&String::from_utf8_lossy(&chunk));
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
    let (_content, _calls, _stop, text) = sse.into_assistant_blocks();
    Ok(text)
}

/// One Claude Vision question about an image, answered as plain text in one piece (no speech).
/// Used by the document scanner (#11) and the Away Mode snapshot note (#20).
pub async fn vision_text(
    http: &reqwest::Client,
    config: &Config,
    vcfg: &VoiceConfig,
    jpeg_or_png: &[u8],
    system: &str,
    prompt: &str,
    max_tokens: u32,
) -> Result<String> {
    use base64::Engine;

    let api_key = config
        .secret("ANTHROPIC_API_KEY")
        .context("ANTHROPIC_API_KEY not configured")?;
    let media_type = match image::guess_format(jpeg_or_png) {
        Ok(image::ImageFormat::Png) => "image/png",
        Ok(image::ImageFormat::WebP) => "image/webp",
        _ => "image/jpeg",
    };
    let model = if vcfg.claude_model.trim().is_empty() {
        VoiceConfig::default_claude_model()
    } else {
        vcfg.claude_model.trim()
    };
    let body = json!({
        "model": model,
        "max_tokens": max_tokens,
        "system": system,
        "messages": [{
            "role": "user",
            "content": [
                { "type": "image", "source": { "type": "base64", "media_type": media_type,
                    "data": base64::engine::general_purpose::STANDARD.encode(jpeg_or_png) } },
                { "type": "text", "text": prompt }
            ]
        }]
    });
    let resp = http
        .post(MESSAGES_URL)
        .header("x-api-key", &api_key)
        .header("anthropic-version", "2023-06-01")
        .json(&body)
        .send()
        .await
        .context("Claude Vision request")?;
    let status = resp.status();
    if !status.is_success() {
        anyhow::bail!(
            "Claude Vision HTTP {status}: {}",
            resp.text().await.unwrap_or_default()
        );
    }
    let v: Value = resp.json().await.context("parse Claude Vision answer")?;
    Ok(text_of_message(&v))
}
