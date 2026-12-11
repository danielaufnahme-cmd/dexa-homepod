//! `[voice]` config section: models, voice id, listener and sound-guard settings.

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct VoiceConfig {
    pub listener_python: String,
    pub listener_script: String,
    pub wake_model: String,
    pub claude_model: String,
    pub calendar_model: String,
    pub voice_id: String,
    pub sound_guard: bool,
    pub vad_threshold: f32,
}

impl VoiceConfig {
    pub const fn default_claude_model() -> &'static str {
        "claude-sonnet-5-5"
    }
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            listener_python: "python3".into(),
            listener_script: String::new(),
            wake_model: String::new(),
            claude_model: Self::default_claude_model().into(),
            calendar_model: Self::default_claude_model().into(),
            voice_id: String::new(),
            sound_guard: false,
            vad_threshold: 450.0,
        }
    }
}
