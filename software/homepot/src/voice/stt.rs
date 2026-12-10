//! ElevenLabs Scribe speech-to-text client (`POST /v1/speech-to-text`).

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::config::Config;

const STT_URL: &str = "https://api.elevenlabs.io/v1/speech-to-text";

#[derive(Deserialize)]
struct SttResponse {
    text: String,
}

/// Encode 16 kHz mono signed 16-bit PCM into an in-memory RIFF/WAV buffer.
pub fn encode_wav_16k_mono(samples: &[i16]) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36 + data_bytes;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16_u32.to_le_bytes()); // PCM fmt chunk size
    out.extend_from_slice(&1_u16.to_le_bytes()); // PCM format = 1
    out.extend_from_slice(&1_u16.to_le_bytes()); // 1 channel
    out.extend_from_slice(&16_000_u32.to_le_bytes()); // 16 kHz
    out.extend_from_slice(&32_000_u32.to_le_bytes()); // byte rate = 16000 * 1 * 2
    out.extend_from_slice(&2_u16.to_le_bytes()); // block align = 2
    out.extend_from_slice(&16_u16.to_le_bytes()); // bits per sample = 16
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// Build a multipart/form-data body without relying on reqwest's optional multipart feature.
fn build_multipart_body(wav_bytes: &[u8], boundary: &str) -> Vec<u8> {
    let mut body = Vec::with_capacity(wav_bytes.len() + 256);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\n\
             Content-Disposition: form-data; name=\"model_id\"\r\n\r\n\
             scribe_v1\r\n\
             --{boundary}\r\n\
             Content-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\n\
             Content-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(wav_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

/// Transcribe 16 kHz mono PCM using ElevenLabs Scribe (`scribe_v1`).
pub async fn transcribe(
    http: &reqwest::Client,
    config: &Config,
    samples: &[i16],
) -> Result<String> {
    if samples.is_empty() {
        return Ok(String::new());
    }
    let api_key = config
        .secret("ELEVENLABS_API_KEY")
        .context("ELEVENLABS_API_KEY missing in secrets.toml or environment")?;
    let wav = encode_wav_16k_mono(samples);
    let boundary = "----HomepotSttBoundary9e2a4c7b";
    let body = build_multipart_body(&wav, boundary);

    let resp = http
        .post(STT_URL)
        .header("xi-api-key", api_key)
        .header(
            "Content-Type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(body)
        .send()
        .await
        .context("send ElevenLabs STT request")?;

    let status = resp.status();
    if !status.is_success() {
        let err_body = resp.text().await.unwrap_or_default();
        anyhow::bail!("ElevenLabs STT failed ({status}): {err_body}");
    }

    let parsed: SttResponse = resp.json().await.context("parse ElevenLabs STT JSON")?;
    Ok(parsed.text.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_is_valid() {
        let samples = [0_i16, 1000, -1000, 32767];
        let wav = encode_wav_16k_mono(&samples);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(wav.len(), 44 + samples.len() * 2);
        let data_len = u32::from_le_bytes(wav[40..44].try_into().unwrap());
        assert_eq!(data_len, 8);
    }

    #[test]
    fn multipart_body_contains_model_and_wav() {
        let wav = encode_wav_16k_mono(&[1, 2]);
        let body = build_multipart_body(&wav, "BOUND");
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("--BOUND\r\n"));
        assert!(text.contains("name=\"model_id\"\r\n\r\nscribe_v1"));
        assert!(text.contains("filename=\"audio.wav\""));
        assert!(text.ends_with("--BOUND--\r\n"));
    }
}
