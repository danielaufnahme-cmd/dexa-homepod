//! Telegram Bot API long-polling (recipe URLs) & Event::SoundAlert forwarding.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::bus::{Bus, Event};
use crate::config::Config;
use crate::services::ServiceState;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct TelegramConfig {
    pub allowed_chat_ids: Vec<i64>,
    pub poll_timeout_s: u64,
}

impl Default for TelegramConfig {
    fn default() -> Self {
        Self {
            allowed_chat_ids: Vec::new(),
            poll_timeout_s: 25,
        }
    }
}

pub fn spawn(bus: Bus, config: Arc<Config>, state: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let Some(token) = config
        .secret("TELEGRAM_BOT_TOKEN")
        .filter(|t| !t.trim().is_empty())
    else {
        tracing::info!("telegram: disabled (TELEGRAM_BOT_TOKEN not set)");
        return;
    };
    let cfg: TelegramConfig = config.section("telegram");
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(cfg.poll_timeout_s + 15))
        .build()
        .unwrap_or_default();

    // 1. SoundAlert -> Telegram alert
    let mut rx = bus.subscribe();
    let token_alert = token.clone();
    let http_alert = http.clone();
    let chats_alert = cfg.allowed_chat_ids.clone();
    rt.spawn(async move {
        let mut last_sent: HashMap<String, Instant> = HashMap::new();
        while let Ok(ev) = rx.recv().await {
            if let Event::SoundAlert { kind, confidence } = ev {
                // In Away Mode the security sounds go out with a camera picture (services/alerts.rs).
                let away_handles = crate::services::alerts::away_label(&kind).is_some()
                    && crate::services::state().is_some_and(|st| st.vision.snapshot().away_mode);
                if chats_alert.is_empty() || away_handles {
                    continue;
                }
                let now = Instant::now();
                if last_sent
                    .get(&kind)
                    .is_some_and(|prev| now.duration_since(*prev) < Duration::from_secs(30))
                {
                    continue;
                }
                last_sent.insert(kind.clone(), now);
                let text = format!(
                    "Home Sound Guard alert: detected '{}' ({:.0}% confidence).",
                    kind,
                    confidence * 100.0
                );
                for chat_id in &chats_alert {
                    let _ = send_message(&http_alert, &token_alert, *chat_id, &text).await;
                }
            }
        }
    });

    // 2. Long-polling getUpdates for recipe URLs
    rt.spawn(async move {
        let mut offset: i64 = 0;
        loop {
            let url = format!(
                "https://api.telegram.org/bot{token}/getUpdates?offset={offset}&timeout={}",
                cfg.poll_timeout_s
            );
            let Ok(resp) = http.get(&url).send().await else {
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            };
            let Ok(val) = resp.json::<serde_json::Value>().await else {
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            };
            let Some(updates) = val.get("result").and_then(|r| r.as_array()) else {
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            };
            for upd in updates {
                if let Some(uid) = upd.get("update_id").and_then(|v| v.as_i64()) {
                    offset = offset.max(uid + 1);
                }
                let Some(msg) = upd.get("message") else { continue };
                let Some(chat_id) = msg.pointer("/chat/id").and_then(|v| v.as_i64()) else { continue };
                if !cfg.allowed_chat_ids.is_empty() && !cfg.allowed_chat_ids.contains(&chat_id) {
                    tracing::warn!("telegram: ignoring unauthorized chat_id {chat_id}");
                    continue;
                }
                let Some(text) = msg.get("text").and_then(|v| v.as_str()) else { continue };

                if let Some(recipe_url) = extract_first_url(text) {
                    let _ = send_message(&http, &token, chat_id, "Fetching recipe...").await;
                    match state.recipe.fetch_and_open(&recipe_url).await {
                        Ok(r) => {
                            let summary = format!(
                                "Opened '{}'\nServings: {} | Time: {}\n{} ingredients, {} steps.\nSay \"next step\" on Dexa HomePod!",
                                r.title,
                                if r.servings.is_empty() { "?" } else { &r.servings },
                                if r.total_time.is_empty() { "?" } else { &r.total_time },
                                r.ingredients.len(),
                                r.steps.len()
                            );
                            let _ = send_message(&http, &token, chat_id, &summary).await;
                        }
                        Err(e) => {
                            let _ = send_message(&http, &token, chat_id, &format!("Could not parse recipe: {e}")).await;
                        }
                    }
                } else if text.trim() == "/ping" {
                    let _ = send_message(&http, &token, chat_id, "Dexa HomePod online.").await;
                }
            }
        }
    });
}

async fn send_message(
    http: &reqwest::Client,
    token: &str,
    chat_id: i64,
    text: &str,
) -> anyhow::Result<()> {
    let url = format!("https://api.telegram.org/bot{token}/sendMessage");
    http.post(url)
        .json(&serde_json::json!({ "chat_id": chat_id, "text": text }))
        .send()
        .await?;
    Ok(())
}

/// Explicitly send a message to configured `allowed_chat_ids` (used only when user asks to export).
pub async fn send_to_allowed(config: &Config, text: &str) -> anyhow::Result<usize> {
    let token = config
        .secret("TELEGRAM_BOT_TOKEN")
        .filter(|t| !t.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("TELEGRAM_BOT_TOKEN is not configured"))?;
    let cfg: TelegramConfig = config.section("telegram");
    anyhow::ensure!(
        !cfg.allowed_chat_ids.is_empty(),
        "[telegram] allowed_chat_ids is empty"
    );
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()?;
    let mut sent = 0usize;
    for chat_id in &cfg.allowed_chat_ids {
        send_message(&http, &token, *chat_id, text).await?;
        sent += 1;
    }
    Ok(sent)
}

/// Send a JPEG with a caption to the configured `allowed_chat_ids` (scans, Away Mode snapshots).
pub async fn send_photo_to_allowed(
    config: &Config,
    caption: &str,
    jpeg: &[u8],
) -> anyhow::Result<usize> {
    let token = config
        .secret("TELEGRAM_BOT_TOKEN")
        .filter(|t| !t.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("TELEGRAM_BOT_TOKEN is not configured"))?;
    let cfg: TelegramConfig = config.section("telegram");
    anyhow::ensure!(
        !cfg.allowed_chat_ids.is_empty(),
        "[telegram] allowed_chat_ids is empty"
    );
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()?;
    let caption: String = caption.chars().take(1000).collect();
    let mut sent = 0usize;
    for chat_id in &cfg.allowed_chat_ids {
        let boundary = "----HomepotPhotoBoundary5d1c8e";
        let body = photo_multipart(boundary, *chat_id, &caption, jpeg);
        let resp = http
            .post(format!("https://api.telegram.org/bot{token}/sendPhoto"))
            .header(
                "Content-Type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(body)
            .send()
            .await?;
        anyhow::ensure!(
            resp.status().is_success(),
            "Telegram refused the photo ({})",
            resp.status()
        );
        sent += 1;
    }
    Ok(sent)
}

fn photo_multipart(boundary: &str, chat_id: i64, caption: &str, jpeg: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(jpeg.len() + 512);
    for (name, value) in [
        ("chat_id", chat_id.to_string()),
        ("caption", caption.to_owned()),
    ] {
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"photo\"; filename=\"photo.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(jpeg);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

pub fn extract_first_url(text: &str) -> Option<String> {
    for tok in text.split_whitespace() {
        let clean = tok.trim_matches(|c: char| "<>\"'()[]{}".contains(c));
        if clean.starts_with("https://") || clean.starts_with("http://") {
            return Some(clean.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photo_upload_body_is_well_formed() {
        let body = photo_multipart("B", 42, "Receipt", &[0xFF, 0xD8, 0xFF]);
        let text = String::from_utf8_lossy(&body);
        assert!(text
            .starts_with("--B\r\nContent-Disposition: form-data; name=\"chat_id\"\r\n\r\n42\r\n"));
        assert!(text.contains("name=\"caption\"\r\n\r\nReceipt\r\n"));
        assert!(text.contains("filename=\"photo.jpg\""));
        assert!(body.ends_with(b"\r\n--B--\r\n"));
    }

    #[test]
    fn extracts_url_from_message() {
        assert_eq!(
            extract_first_url("Try this one https://example.com/pancakes!"),
            Some("https://example.com/pancakes!".into())
        );
        assert_eq!(extract_first_url("hello world"), None);
    }
}
