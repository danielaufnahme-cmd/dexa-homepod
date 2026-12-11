//! ElevenLabs streaming TTS (`eleven_flash_v2_5`) decoded via Symphonia and played via `cpal`,
//! plus synthesized listening chime and alarm fallback tones.

mod eq;
mod gate;
#[cfg(test)]
mod gate_tests;
#[cfg(test)]
mod night_voice_tests;
mod player;
mod profile;
mod request;
mod source;
mod speak;
#[cfg(test)]
mod tests;
mod tones;

pub use gate::set_call_speaker_mute;
#[cfg(test)]
pub(crate) use gate::CALL_GATE_TEST;
#[cfg(test)]
pub use gate::{blocked_playbacks, local_output_allowed, LocalSound};
pub use player::play_audio_bytes;
#[cfg(test)]
pub use profile::{current_eq_preset, current_voice_profile, VoiceProfile};
pub use profile::{
    dark_room, night_status_json, select_profile, set_dark_room, set_eq_preset, set_voice_gain,
    set_voice_profile, EqPreset, NightVoiceConfig,
};
pub use speak::{speak, synth_pcm, PCM_RATE};
pub use tones::play_chime;
