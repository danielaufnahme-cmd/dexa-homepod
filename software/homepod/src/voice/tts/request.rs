//! The ElevenLabs request body and its voice settings.

use serde::Serialize;

use super::profile::VoiceProfile;

pub(super) const TTS_BASE: &str = "https://api.elevenlabs.io/v1/text-to-speech";

#[derive(Serialize)]
pub(super) struct TtsRequest<'a> {
    pub(super) text: &'a str,
    pub(super) model_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) voice_settings: Option<VoiceSettings>,
}

/// Sent only at night: a calmer, slower delivery.
#[derive(Serialize)]
pub(super) struct VoiceSettings {
    stability: f32,
    similarity_boost: f32,
    pub(super) speed: f32,
}

pub(super) fn night_settings(p: VoiceProfile) -> Option<VoiceSettings> {
    (p.speed < 0.999).then(|| VoiceSettings {
        stability: 0.7,
        similarity_boost: 0.75,
        speed: p.speed.clamp(0.7, 1.2),
    })
}
