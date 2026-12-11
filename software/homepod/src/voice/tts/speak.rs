//! `speak`: synthesize a sentence with ElevenLabs and play it, plus the raw PCM helpers.

use std::sync::mpsc as std_mpsc;

use anyhow::{Context, Result};
use futures_util::StreamExt;

use crate::config::Config;

use super::player::decode_and_play_mp3;
use super::profile::current_voice_profile;
use super::request::{night_settings, TtsRequest, TTS_BASE};

/// ElevenLabs TTS PCM sample rate used for calls (`output_format=pcm_24000`, exactly half of Opus' 48 kHz).
#[cfg_attr(not(feature = "calls"), allow(dead_code))]
pub const PCM_RATE: u32 = 24_000;

/// Synthesize `text` with the same voice as `speak`, but return raw 24 kHz mono PCM instead of playing it.
/// Used by Matrix calls: the audio goes into the call, never to the local speaker.
#[cfg_attr(not(feature = "calls"), allow(dead_code))]
pub async fn synth_pcm(
    http: &reqwest::Client,
    config: &Config,
    voice_id_cfg: &str,
    text: &str,
) -> Result<Vec<i16>> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let api_key = config
        .secret("ELEVENLABS_API_KEY")
        .context("ELEVENLABS_API_KEY missing in secrets.toml or environment")?;
    let voice_id = config
        .secret("ELEVENLABS_VOICE_ID")
        .filter(|s| !s.is_empty())
        .or_else(|| (!voice_id_cfg.trim().is_empty()).then(|| voice_id_cfg.trim().to_owned()))
        .context("ELEVENLABS_VOICE_ID missing in secrets.toml or [voice] voice_id")?;
    let url = format!("{TTS_BASE}/{voice_id}?output_format=pcm_{PCM_RATE}");
    let resp = http
        .post(&url)
        .header("xi-api-key", api_key)
        .json(&TtsRequest {
            text: trimmed,
            model_id: "eleven_flash_v2_5",
            voice_settings: None,
        })
        .send()
        .await
        .context("send ElevenLabs TTS request")?;
    let status = resp.status();
    if !status.is_success() {
        let err = resp.text().await.unwrap_or_default();
        anyhow::bail!("ElevenLabs TTS failed ({status}): {err}");
    }
    let bytes = resp.bytes().await.context("read ElevenLabs PCM")?;
    Ok(pcm_from_le_bytes(&bytes))
}

/// Signed 16-bit little-endian bytes to samples (a trailing odd byte is dropped).
#[cfg_attr(not(feature = "calls"), allow(dead_code))]
pub fn pcm_from_le_bytes(bytes: &[u8]) -> Vec<i16> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect()
}

/// Stream a single text chunk through ElevenLabs TTS and play it via `cpal`.
pub async fn speak(
    http: &reqwest::Client,
    config: &Config,
    voice_id_cfg: &str,
    text: &str,
) -> Result<()> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let api_key = config
        .secret("ELEVENLABS_API_KEY")
        .context("ELEVENLABS_API_KEY missing in secrets.toml or environment")?;
    let voice_id = config
        .secret("ELEVENLABS_VOICE_ID")
        .filter(|s| !s.is_empty())
        .or_else(|| (!voice_id_cfg.trim().is_empty()).then(|| voice_id_cfg.trim().to_owned()))
        .context("ELEVENLABS_VOICE_ID missing in secrets.toml or [voice] voice_id")?;

    let url = format!("{TTS_BASE}/{voice_id}/stream?output_format=mp3_22050_32");
    let resp = http
        .post(&url)
        .header("xi-api-key", api_key)
        .json(&TtsRequest {
            text: trimmed,
            model_id: "eleven_flash_v2_5",
            voice_settings: night_settings(current_voice_profile()),
        })
        .send()
        .await
        .context("send ElevenLabs TTS request")?;

    let status = resp.status();
    if !status.is_success() {
        let err = resp.text().await.unwrap_or_default();
        anyhow::bail!("ElevenLabs TTS failed ({status}): {err}");
    }

    let (tx, rx) = std_mpsc::sync_channel::<Vec<u8>>(32);
    let play_handle = tokio::task::spawn_blocking(move || decode_and_play_mp3(rx));

    let mut stream = resp.bytes_stream();
    while let Some(item) = stream.next().await {
        match item {
            Ok(bytes) => {
                if !bytes.is_empty() && tx.send(bytes.to_vec()).is_err() {
                    break;
                }
            }
            Err(e) => {
                tracing::warn!("ElevenLabs TTS stream chunk error: {e}");
                break;
            }
        }
    }
    drop(tx);

    match play_handle.await {
        Ok(res) => res,
        Err(e) => anyhow::bail!("TTS playback task panicked: {e}"),
    }
}
