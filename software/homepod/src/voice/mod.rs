//! Voice pipeline orchestrator: mic capture, wake-word listener sidecar, sound guard,
//! ElevenLabs Scribe STT, Anthropic Claude streaming + tools, and ElevenLabs Flash TTS.

pub mod claude;
mod config;
pub mod fast_path;
mod listener;
pub mod mic;
pub mod offline;
mod offline_reply;
mod orchestrator;
pub mod sound_guard;
mod state;
pub mod stt;
#[cfg(test)]
mod tests;
pub mod tts;
mod turn;

pub use config::VoiceConfig;
pub(crate) use offline_reply::is_network_error;
pub use orchestrator::spawn;
#[cfg(feature = "calls")]
pub use state::mic_muted;
pub use state::{is_offline, mic_handle};
