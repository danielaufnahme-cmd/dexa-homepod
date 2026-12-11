//! Media of a Matrix voice call (cargo feature `calls`): WebRTC with str0m (sans-IO, pure-Rust crypto), Opus
//! through libopus, a small polyphase resampler, a STUN binding client for our public address, and the VAD that
//! cuts the caller's speech into utterances. The signalling and every call rule live in `matrix.rs`.
//!
//! One tokio task per call drives the `Rtc` (str0m's rule: every mutation is followed by a full drain of
//! `poll_output`). Audio out is a steady 20 ms Opus frame: the assistant's queued speech, the room microphone
//! during listen-in, or silence. Nothing here ever touches the local speaker.
//!
//! Not implemented: a TURN client (no relay candidate of our own; the caller's TURN relay plus our STUN
//! address covers usual home NATs), renegotiation (`m.call.negotiate`), video, DTMF.
mod driver;
mod factory;
mod resample;
mod stun;

pub use factory::Str0mFactory;
pub use resample::Resampler;
pub use stun::{parse_stun_response, stun_binding_request};

/// Opus in WebRTC: 48 kHz; we send mono 20 ms frames.
pub(super) const RATE: u32 = 48_000;
pub(super) const FRAME_48K: usize = 960;
/// At most this much assistant speech waits in the queue (2 minutes).
pub(super) const MAX_PLAY_SAMPLES: usize = RATE as usize * 120;
pub(super) const MAX_HOST_IPS: usize = 4;

#[cfg(test)]
mod tests;
