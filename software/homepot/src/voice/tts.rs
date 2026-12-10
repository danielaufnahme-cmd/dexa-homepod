//! ElevenLabs streaming TTS (`eleven_flash_v2_5`) decoded via Symphonia and played via `cpal`,
//! plus synthesized listening chime and alarm fallback tones.

use std::collections::VecDeque;
use std::f32::consts::PI;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{mpsc as std_mpsc, Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use futures_util::StreamExt;
use serde::Serialize;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymErr;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::config::Config;

const TTS_BASE: &str = "https://api.elevenlabs.io/v1/text-to-speech";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EqPreset {
    #[default]
    Normal,
    Bass,
    Voice,
    LateNight,
}

static CURRENT_EQ_PRESET: AtomicU8 = AtomicU8::new(0);
/// Voice loudness in percent (100 = as is); the radar scales it with the listener's distance.
static VOICE_GAIN_PCT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);

/// Softer night voice: this multiplies the spoken answers' gain (percent) and the speaking speed goes down a little.
/// It touches only the voice: the speaker volume and the music are never capped by it.
static SOFT_GAIN_PCT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);
static SOFT_SPEED_PCT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);
static DARK_ROOM: AtomicBool = AtomicBool::new(false);

/// `[voice_night]`: the softer voice between `start_hour` and `end_hour` (local clock), or whenever the room is dark.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(default)]
pub struct NightVoiceConfig {
    pub enabled: bool,
    pub start_hour: u8,
    pub end_hour: u8,
    /// Gain multiplier of the voice at night (0.3..=1.0).
    pub gain: f32,
    /// Speaking speed at night (0.7..=1.0; 1.0 = normal).
    pub speed: f32,
    /// Also go soft when the radar's camera says the room is dark.
    pub when_dark: bool,
}

impl Default for NightVoiceConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            start_hour: 22,
            end_hour: 7,
            gain: 0.7,
            speed: 0.9,
            when_dark: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceProfile {
    pub gain: f32,
    pub speed: f32,
}

impl VoiceProfile {
    pub const NORMAL: Self = Self {
        gain: 1.0,
        speed: 1.0,
    };
}

/// Which voice to use now. Pure: hour 0..=23, `dark` = the radar says the room is dark.
pub fn select_profile(cfg: &NightVoiceConfig, hour: u8, dark: bool) -> VoiceProfile {
    let h = hour % 24;
    let (s, e) = (cfg.start_hour % 24, cfg.end_hour % 24);
    let in_hours = if s == e {
        false
    } else if s < e {
        h >= s && h < e
    } else {
        h >= s || h < e
    };
    if cfg.enabled && (in_hours || (cfg.when_dark && dark)) {
        VoiceProfile {
            gain: cfg.gain.clamp(0.3, 1.0),
            speed: cfg.speed.clamp(0.7, 1.0),
        }
    } else {
        VoiceProfile::NORMAL
    }
}

/// Use `p` for the next spoken answers.
pub fn set_voice_profile(p: VoiceProfile) {
    SOFT_GAIN_PCT.store(
        (p.gain.clamp(0.3, 1.0) * 100.0).round() as u32,
        Ordering::Relaxed,
    );
    SOFT_SPEED_PCT.store(
        (p.speed.clamp(0.7, 1.0) * 100.0).round() as u32,
        Ordering::Relaxed,
    );
}

pub fn current_voice_profile() -> VoiceProfile {
    VoiceProfile {
        gain: SOFT_GAIN_PCT.load(Ordering::Relaxed) as f32 / 100.0,
        speed: SOFT_SPEED_PCT.load(Ordering::Relaxed) as f32 / 100.0,
    }
}

/// The radar's camera brightness verdict (dark room), set by the radar service.
pub fn set_dark_room(dark: bool) {
    DARK_ROOM.store(dark, Ordering::Relaxed);
}

pub fn dark_room() -> bool {
    DARK_ROOM.load(Ordering::Relaxed)
}

/// For the web panel.
pub fn night_status_json(config: &Config, night_mode: bool) -> serde_json::Value {
    use chrono::Timelike;
    let cfg: NightVoiceConfig = config.section("voice_night");
    let now = select_profile(&cfg, chrono::Local::now().hour() as u8, dark_room());
    serde_json::json!({
        "enabled": cfg.enabled, "start_hour": cfg.start_hour, "end_hour": cfg.end_hour, "gain": cfg.gain, "speed": cfg.speed, "when_dark": cfg.when_dark,
        "dark_room": dark_room(), "night_mode_on": night_mode, "soft_now": now != VoiceProfile::NORMAL,
        "current": { "gain": current_voice_profile().gain, "speed": current_voice_profile().speed },
        "note": "Only the voice gets softer; the speaker volume and the music are not limited.",
    })
}

/// Scale spoken answers (0.5..=2.0).
pub fn set_voice_gain(gain: f32) {
    VOICE_GAIN_PCT.store(
        (gain.clamp(0.5, 2.0) * 100.0).round() as u32,
        Ordering::Relaxed,
    );
}

impl EqPreset {
    const fn to_u8(self) -> u8 {
        match self {
            Self::Normal => 0,
            Self::Bass => 1,
            Self::Voice => 2,
            Self::LateNight => 3,
        }
    }

    const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Bass,
            2 => Self::Voice,
            3 => Self::LateNight,
            _ => Self::Normal,
        }
    }
}

/// Set the active global TTS EQ / loudness preset.
pub fn set_eq_preset(preset: EqPreset) {
    CURRENT_EQ_PRESET.store(preset.to_u8(), Ordering::Relaxed);
}

/// Return the active global TTS EQ / loudness preset.
pub fn current_eq_preset() -> EqPreset {
    EqPreset::from_u8(CURRENT_EQ_PRESET.load(Ordering::Relaxed))
}

#[derive(Default, Clone)]
struct EqState {
    lp_bass: f32,
    hp_voice_lp: f32,
    pres_voice_lp: f32,
    ln_hp_lp: f32,
    ln_lp: f32,
    ln_env: f32,
}

#[inline]
fn one_pole_alpha(cutoff_hz: f32, sample_rate: u32) -> f32 {
    let nyquist = (sample_rate as f32 * 0.45).max(1.0);
    let fc = cutoff_hz.clamp(1.0, nyquist);
    1.0 - (-2.0 * PI * fc / sample_rate as f32).exp()
}

#[inline]
fn soft_limit(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    let ax = x.abs();
    if ax <= 0.8 {
        x
    } else {
        let excess = ax - 0.8;
        let compressed = 0.8 + 0.2 * (excess / (0.2 + excess));
        x.signum() * compressed
    }
}

impl EqState {
    fn process_strided(
        &mut self,
        samples: &mut [f32],
        offset: usize,
        stride: usize,
        sample_rate: u32,
        preset: EqPreset,
    ) {
        if samples.is_empty() || sample_rate == 0 || stride == 0 || offset >= stride {
            return;
        }
        if preset == EqPreset::Normal {
            return;
        }

        match preset {
            EqPreset::Normal => {}
            EqPreset::Bass => {
                let alpha_bass = one_pole_alpha(180.0, sample_rate);
                let bass_boost = 10.0_f32.powf(4.0 / 20.0) - 1.0;
                for s in samples.iter_mut().skip(offset).step_by(stride) {
                    let x = *s;
                    self.lp_bass += alpha_bass * (x - self.lp_bass);
                    *s = soft_limit(x + bass_boost * self.lp_bass);
                }
            }
            EqPreset::Voice => {
                let alpha_hp = one_pole_alpha(120.0, sample_rate);
                let alpha_pres = one_pole_alpha(1200.0, sample_rate);
                let pres_boost = 10.0_f32.powf(3.5 / 20.0) - 1.0;
                for s in samples.iter_mut().skip(offset).step_by(stride) {
                    let x = *s;
                    self.hp_voice_lp += alpha_hp * (x - self.hp_voice_lp);
                    let hp = x - self.hp_voice_lp;
                    self.pres_voice_lp += alpha_pres * (hp - self.pres_voice_lp);
                    let high = hp - self.pres_voice_lp;
                    *s = soft_limit(hp + pres_boost * high);
                }
            }
            EqPreset::LateNight => {
                let alpha_hp = one_pole_alpha(90.0, sample_rate);
                let alpha_lp = one_pole_alpha(5500.0, sample_rate);
                let attack = 1.0 - (-1.0 / (0.005 * sample_rate as f32).max(1.0)).exp();
                let release = 1.0 - (-1.0 / (0.080 * sample_rate as f32).max(1.0)).exp();
                let threshold = 0.14_f32;
                let ratio = 3.0_f32;
                let makeup = 1.25_f32;
                for s in samples.iter_mut().skip(offset).step_by(stride) {
                    let x = *s;
                    self.ln_hp_lp += alpha_hp * (x - self.ln_hp_lp);
                    let hp = x - self.ln_hp_lp;
                    self.ln_lp += alpha_lp * (hp - self.ln_lp);
                    let band = self.ln_lp;

                    let level = band.abs();
                    let coeff = if level > self.ln_env { attack } else { release };
                    self.ln_env += coeff * (level - self.ln_env);
                    let comp_gain = if self.ln_env > threshold {
                        (threshold + (self.ln_env - threshold) / ratio) / self.ln_env
                    } else {
                        1.0
                    };
                    *s = soft_limit(band * comp_gain * makeup);
                }
            }
        }
    }
}

/// Apply a lightweight first-order shelving EQ and soft limiter in-place (the player uses `EqState` directly; tests use this).
#[cfg(test)]
pub fn apply_eq(samples: &mut [f32], sample_rate: u32, preset: EqPreset) {
    EqState::default().process_strided(samples, 0, 1, sample_rate, preset);
}

#[derive(Serialize)]
struct TtsRequest<'a> {
    text: &'a str,
    model_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    voice_settings: Option<VoiceSettings>,
}

/// Sent only at night: a calmer, slower delivery.
#[derive(Serialize)]
struct VoiceSettings {
    stability: f32,
    similarity_boost: f32,
    speed: f32,
}

fn night_settings(p: VoiceProfile) -> Option<VoiceSettings> {
    (p.speed < 0.999).then(|| VoiceSettings {
        stability: 0.7,
        similarity_boost: 0.75,
        speed: p.speed.clamp(0.7, 1.2),
    })
}

/// Non-seekable blocking byte-stream adapter for Symphonia's `MediaSourceStream`.
struct ChannelMediaSource {
    rx: Mutex<std_mpsc::Receiver<Vec<u8>>>,
    cur: Vec<u8>,
    pos: usize,
    eof: bool,
}

impl ChannelMediaSource {
    fn new(rx: std_mpsc::Receiver<Vec<u8>>) -> Self {
        Self {
            rx: Mutex::new(rx),
            cur: Vec::new(),
            pos: 0,
            eof: false,
        }
    }
}

impl Read for ChannelMediaSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        while self.pos >= self.cur.len() {
            if self.eof {
                return Ok(0);
            }
            let recv_res = self.rx.lock().unwrap().recv();
            match recv_res {
                Ok(chunk) if chunk.is_empty() => continue,
                Ok(chunk) => {
                    self.cur = chunk;
                    self.pos = 0;
                }
                Err(_) => {
                    self.eof = true;
                    return Ok(0);
                }
            }
        }
        let avail = &self.cur[self.pos..];
        let n = avail.len().min(buf.len());
        buf[..n].copy_from_slice(&avail[..n]);
        self.pos += n;
        Ok(n)
    }
}

impl Seek for ChannelMediaSource {
    fn seek(&mut self, _pos: SeekFrom) -> io::Result<u64> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "streaming source is not seekable",
        ))
    }
}

impl MediaSource for ChannelMediaSource {
    fn is_seekable(&self) -> bool {
        false
    }

    fn byte_len(&self) -> Option<u64> {
        None
    }
}

// ------------------------------------------------------------ call speaker gate

/// What a local playback is, for the call speaker gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalSound {
    /// TTS, offline voice, intercom messages, test sounds.
    Speech,
    /// The listening chime.
    Chime,
    /// Alarm / timer ringing tone (safety-relevant).
    Alarm,
}

/// A Matrix voice call holds the room speaker silent (`CallSession::speaker_muted`).
static CALL_SPEAKER_MUTE: AtomicBool = AtomicBool::new(false);
/// `[matrix] call_mute_alarms`: alarms are silenced too during a call (default: they still ring).
static CALL_MUTE_ALARMS: AtomicBool = AtomicBool::new(false);
static BLOCKED_PLAYBACKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Set by the call runner on every call phase change (and cleared when the call ends, also on errors).
pub fn set_call_speaker_mute(muted: bool, mute_alarms: bool) {
    CALL_MUTE_ALARMS.store(mute_alarms, Ordering::SeqCst);
    CALL_SPEAKER_MUTE.store(muted, Ordering::SeqCst);
}

/// May this sound reach the local speaker right now?
pub fn local_output_allowed(kind: LocalSound) -> bool {
    // School mode, a class recording, School Carry Mode: nothing at all, alarms included.
    if !crate::services::school::audio_allowed() {
        return false;
    }
    if !CALL_SPEAKER_MUTE.load(Ordering::SeqCst) {
        return true;
    }
    kind == LocalSound::Alarm && !CALL_MUTE_ALARMS.load(Ordering::SeqCst)
}

/// How many local playbacks the call gate has refused (diagnostics and tests).
#[allow(dead_code)] // diagnostics and tests
pub fn blocked_playbacks() -> u64 {
    BLOCKED_PLAYBACKS.load(Ordering::SeqCst)
}

/// Output audio sink wrapping `cpal` with linear resampling and channel adaptation.
struct AudioSink {
    queue: Arc<Mutex<VecDeque<f32>>>,
    finished: Arc<AtomicBool>,
    out_rate: u32,
    out_channels: usize,
    _stream: cpal::Stream,
}

impl AudioSink {
    /// The single entry to the local speaker: every TTS, chime, tone and clip passes here.
    fn open(kind: LocalSound) -> Option<Self> {
        if !local_output_allowed(kind) {
            BLOCKED_PLAYBACKS.fetch_add(1, Ordering::SeqCst);
            tracing::debug!(
                "local playback of {kind:?} held back: a call holds the speaker silent"
            );
            return None;
        }
        let host = cpal::default_host();
        let device = host.default_output_device()?;
        let supported = device.default_output_config().ok()?;
        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let out_rate = config.sample_rate.0;
        let out_channels = config.channels as usize;

        let queue: Arc<Mutex<VecDeque<f32>>> =
            Arc::new(Mutex::new(VecDeque::with_capacity(out_rate as usize)));
        let finished = Arc::new(AtomicBool::new(false));
        let q_cb = queue.clone();
        let err_cb = |err| tracing::warn!("TTS output stream error: {err}");

        let stream = match sample_format {
            SampleFormat::F32 => device.build_output_stream(
                &config,
                move |out: &mut [f32], _| {
                    let mut q = q_cb.lock().unwrap();
                    let n = out.len().min(q.len());
                    for (dst, s) in out[..n].iter_mut().zip(q.drain(..n)) {
                        *dst = s;
                    }
                    out[n..].fill(0.0);
                },
                err_cb,
                None,
            ),
            SampleFormat::I16 => device.build_output_stream(
                &config,
                move |out: &mut [i16], _| {
                    let mut q = q_cb.lock().unwrap();
                    let n = out.len().min(q.len());
                    for (dst, s) in out[..n].iter_mut().zip(q.drain(..n)) {
                        *dst = (s.clamp(-1.0, 1.0) * 32_767.0) as i16;
                    }
                    out[n..].fill(0);
                },
                err_cb,
                None,
            ),
            SampleFormat::U16 => device.build_output_stream(
                &config,
                move |out: &mut [u16], _| {
                    let mut q = q_cb.lock().unwrap();
                    let n = out.len().min(q.len());
                    for (dst, s) in out[..n].iter_mut().zip(q.drain(..n)) {
                        *dst = ((s.clamp(-1.0, 1.0) * 32_767.0) + 32_768.0) as u16;
                    }
                    out[n..].fill(32_768);
                },
                err_cb,
                None,
            ),
            other => {
                tracing::warn!("unsupported output sample format: {other:?}");
                return None;
            }
        }
        .ok()?;

        if let Err(e) = stream.play() {
            tracing::warn!("failed to play output stream: {e}");
            return None;
        }

        Some(Self {
            queue,
            finished,
            out_rate,
            out_channels,
            _stream: stream,
        })
    }

    /// Push interleaved `f32` samples at `(in_rate, in_channels)` with linear resampling.
    fn push_resampled(&self, samples: &[f32], in_rate: u32, in_channels: usize) {
        if samples.is_empty() || in_rate == 0 || in_channels == 0 {
            return;
        }
        let in_frames = samples.len() / in_channels;
        if in_frames == 0 {
            return;
        }

        // Throttle producer slightly if > 1.5s already buffered to bound RAM on Pi Zero 2 W.
        let max_queued = self.out_rate as usize * self.out_channels * 3 / 2;
        while !self.finished.load(Ordering::Relaxed) {
            let len = self.queue.lock().unwrap().len();
            if len < max_queued {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        let mut converted = Vec::with_capacity(
            (in_frames * self.out_rate as usize / in_rate as usize + 4) * self.out_channels,
        );
        let ratio = in_rate as f64 / self.out_rate as f64;
        let out_frames = ((in_frames as f64) / ratio).floor() as usize;

        for of in 0..out_frames {
            let pos = (of as f64) * ratio;
            let idx0 = (pos as usize).min(in_frames - 1);
            let idx1 = (idx0 + 1).min(in_frames - 1);
            let frac = (pos - idx0 as f64) as f32;

            for ch in 0..self.out_channels {
                let src_ch = ch.min(in_channels - 1);
                let s0 = samples[idx0 * in_channels + src_ch];
                let s1 = samples[idx1 * in_channels + src_ch];
                converted.push(s0 + (s1 - s0) * frac);
            }
        }

        let mut q = self.queue.lock().unwrap();
        q.extend(converted);
    }

    fn drain(&self) {
        loop {
            let remaining = self.queue.lock().unwrap().len();
            if remaining == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        // Extra hardware buffer tail flush.
        std::thread::sleep(Duration::from_millis(60));
    }
}

fn decode_and_play_mp3(rx: std_mpsc::Receiver<Vec<u8>>) -> Result<()> {
    decode_and_play(rx, "mp3", LocalSound::Speech)
}

/// Play a whole audio file held in memory (MP3 or WAV) through the speaker, blocking until done.
/// Used by the offline Piper voice (#24) and the intercom audio upload (#16).
pub fn play_audio_bytes(bytes: Vec<u8>, ext: &str) -> Result<()> {
    let (tx, rx) = std_mpsc::sync_channel::<Vec<u8>>(1);
    tx.send(bytes).ok();
    drop(tx);
    decode_and_play(rx, ext, LocalSound::Speech)
}

fn decode_and_play(rx: std_mpsc::Receiver<Vec<u8>>, ext: &str, kind: LocalSound) -> Result<()> {
    let source = ChannelMediaSource::new(rx);
    let mss = MediaSourceStream::new(
        Box::new(source),
        MediaSourceStreamOptions {
            buffer_len: 64 * 1024,
        },
    );
    let mut hint = Hint::new();
    hint.with_extension(ext);

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions {
                enable_gapless: true,
                ..Default::default()
            },
            &MetadataOptions::default(),
        )
        .context("probe MP3 stream")?;

    let mut reader = probed.format;
    let track = reader
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .context("no audio track in TTS stream")?;
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .context("create MP3 decoder")?;

    let Some(sink) = AudioSink::open(kind) else {
        if local_output_allowed(kind) {
            tracing::warn!("no audio output device; skipping TTS playback");
        }
        return Ok(());
    };

    let mut sbuf: Option<SampleBuffer<f32>> = None;
    let mut eq_states: Vec<EqState> = Vec::new();
    loop {
        let packet = match reader.next_packet() {
            Ok(p) => p,
            Err(SymErr::IoError(e)) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(SymErr::ResetRequired) => break,
            Err(e) => {
                tracing::warn!("MP3 stream read error: {e}");
                break;
            }
        };
        if packet.track_id() != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(buf) => {
                if buf.frames() == 0 {
                    continue;
                }
                let spec = *buf.spec();
                let ch = spec.channels.count();
                let cap = buf.capacity() * ch;
                if sbuf.as_ref().is_none_or(|b| b.capacity() < cap) {
                    sbuf = Some(SampleBuffer::new(buf.capacity() as u64, spec));
                }
                let sb = sbuf.as_mut().unwrap();
                sb.copy_interleaved_ref(buf);
                let preset = current_eq_preset();
                if preset != EqPreset::Normal && ch > 0 {
                    if eq_states.len() != ch {
                        eq_states.resize_with(ch, EqState::default);
                    }
                    let samples = sb.samples_mut();
                    for (c, state) in eq_states.iter_mut().enumerate() {
                        state.process_strided(samples, c, ch, spec.rate, preset);
                    }
                }
                let gain = VOICE_GAIN_PCT.load(Ordering::Relaxed)
                    * SOFT_GAIN_PCT.load(Ordering::Relaxed)
                    / 100;
                if gain != 100 {
                    let g = gain as f32 / 100.0;
                    for x in sb.samples_mut() {
                        *x = (*x * g).clamp(-1.0, 1.0);
                    }
                }
                sink.push_resampled(sb.samples(), spec.rate, ch);
            }
            Err(SymErr::DecodeError(_)) => continue,
            Err(_) => break,
        }
    }
    sink.drain();
    Ok(())
}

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

fn play_mono_samples(sample_rate: u32, samples: &[f32], kind: LocalSound) {
    let Some(sink) = AudioSink::open(kind) else {
        tracing::debug!("no audio output device; skipping tone playback");
        return;
    };
    sink.push_resampled(samples, sample_rate, 1);
    sink.drain();
}

fn synth_tone(sample_rate: u32, freq_hz: f32, dur_ms: u32, amp: f32) -> Vec<f32> {
    let n = (sample_rate as usize * dur_ms as usize) / 1000;
    let fade = (n / 5).max(1);
    (0..n)
        .map(|i| {
            let env = if i < fade {
                0.5 * (1.0 - (PI * i as f32 / fade as f32).cos())
            } else if i >= n - fade {
                0.5 * (1.0 - (PI * (n - 1 - i) as f32 / fade as f32).cos())
            } else {
                1.0
            };
            (2.0 * PI * freq_hz * (i as f32) / sample_rate as f32).sin() * amp * env
        })
        .collect()
}

/// Play a soft two-tone listening chime (523 Hz -> 659 Hz).
pub fn play_chime() {
    let sr = 22_050;
    let mut pcm = synth_tone(sr, 523.25, 95, 0.16);
    pcm.extend(std::iter::repeat_n(0.0, sr as usize / 40)); // 25 ms gap
    pcm.extend(synth_tone(sr, 659.25, 130, 0.16));
    play_mono_samples(sr, &pcm, LocalSound::Chime);
}

/// Play a clear alarm/timer ringing fallback tone.
pub fn play_alarm_tone() {
    let sr = 22_050;
    let mut pcm = Vec::new();
    for _ in 0..3 {
        pcm.extend(synth_tone(sr, 880.0, 120, 0.22));
        pcm.extend(std::iter::repeat_n(0.0, sr as usize / 15));
    }
    play_mono_samples(sr, &pcm, LocalSound::Alarm);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rms(samples: &[f32]) -> f32 {
        let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
        (sum_sq / samples.len() as f32).sqrt()
    }

    fn sine_wave(sr: u32, freq_hz: f32, len: usize, amp: f32) -> Vec<f32> {
        (0..len)
            .map(|i| (2.0 * PI * freq_hz * i as f32 / sr as f32).sin() * amp)
            .collect()
    }

    #[test]
    fn eq_preset_global_atomic_round_trip() {
        let prev = current_eq_preset();
        for preset in [
            EqPreset::Normal,
            EqPreset::Bass,
            EqPreset::Voice,
            EqPreset::LateNight,
        ] {
            set_eq_preset(preset);
            assert_eq!(current_eq_preset(), preset);
        }
        set_eq_preset(prev);
    }

    #[test]
    fn apply_eq_presets_behave_as_designed() {
        let sr = 22_050;
        let len = 4_096;

        // Normal is pass-through.
        let orig = sine_wave(sr, 440.0, len, 0.25);
        let mut normal = orig.clone();
        apply_eq(&mut normal, sr, EqPreset::Normal);
        assert_eq!(normal, orig);

        // Bass boosts 80 Hz noticeably while leaving 3 kHz near unity.
        let low_base = sine_wave(sr, 80.0, len, 0.2);
        let mut low_bass = low_base.clone();
        apply_eq(&mut low_bass, sr, EqPreset::Bass);
        assert!(rms(&low_bass[len / 2..]) > rms(&low_base[len / 2..]) * 1.25);

        let high_base = sine_wave(sr, 3000.0, len, 0.2);
        let mut high_bass = high_base.clone();
        apply_eq(&mut high_bass, sr, EqPreset::Bass);
        let bass_high_ratio = rms(&high_bass[len / 2..]) / rms(&high_base[len / 2..]);
        assert!((bass_high_ratio - 1.0).abs() < 0.08);

        // Voice attenuates 60 Hz rumble and boosts 3 kHz presence.
        let mut low_voice = sine_wave(sr, 60.0, len, 0.2);
        apply_eq(&mut low_voice, sr, EqPreset::Voice);
        assert!(rms(&low_voice[len / 2..]) < rms(&low_base[len / 2..]) * 0.65);

        let mut high_voice = high_base.clone();
        apply_eq(&mut high_voice, sr, EqPreset::Voice);
        assert!(rms(&high_voice[len / 2..]) > rms(&high_base[len / 2..]) * 1.2);

        // LateNight compresses loud peaks and limits within [-1.0, 1.0].
        let loud_orig = sine_wave(sr, 1000.0, len, 0.7);
        let mut late_loud = loud_orig.clone();
        apply_eq(&mut late_loud, sr, EqPreset::LateNight);
        assert!(late_loud.iter().all(|&s| s.is_finite() && s.abs() <= 1.0));
        assert!(rms(&late_loud[len / 2..]) < rms(&loud_orig[len / 2..]));
    }
}

#[cfg(test)]
mod night_voice_tests {
    use super::*;

    #[test]
    fn the_soft_voice_follows_the_night_hours_and_the_dark() {
        let cfg = NightVoiceConfig::default(); // 22 to 7, gain 0.7, speed 0.9
        assert_eq!(select_profile(&cfg, 14, false), VoiceProfile::NORMAL);
        assert_eq!(select_profile(&cfg, 21, false), VoiceProfile::NORMAL);
        for h in [22, 23, 0, 3, 6] {
            assert_eq!(
                select_profile(&cfg, h, false),
                VoiceProfile {
                    gain: 0.7,
                    speed: 0.9
                },
                "{h}"
            );
        }
        assert_eq!(select_profile(&cfg, 7, false), VoiceProfile::NORMAL);
        // a dark room at noon is soft too, unless that is switched off
        assert_ne!(select_profile(&cfg, 12, true), VoiceProfile::NORMAL);
        assert_eq!(
            select_profile(
                &NightVoiceConfig {
                    when_dark: false,
                    ..cfg.clone()
                },
                12,
                true
            ),
            VoiceProfile::NORMAL
        );
        assert_eq!(
            select_profile(
                &NightVoiceConfig {
                    enabled: false,
                    ..cfg.clone()
                },
                23,
                true
            ),
            VoiceProfile::NORMAL
        );
        // same start and end = never by the clock; daytime window works without wrapping
        assert_eq!(
            select_profile(
                &NightVoiceConfig {
                    start_hour: 5,
                    end_hour: 5,
                    ..cfg.clone()
                },
                5,
                false
            ),
            VoiceProfile::NORMAL
        );
        assert_ne!(
            select_profile(
                &NightVoiceConfig {
                    start_hour: 13,
                    end_hour: 15,
                    ..cfg.clone()
                },
                14,
                false
            ),
            VoiceProfile::NORMAL
        );
        // nonsense settings are clamped: never silent, never louder than normal
        let wild = NightVoiceConfig {
            gain: 0.0,
            speed: 5.0,
            ..cfg.clone()
        };
        assert_eq!(
            select_profile(&wild, 23, false),
            VoiceProfile {
                gain: 0.3,
                speed: 1.0
            }
        );
        let loud = NightVoiceConfig { gain: 9.0, ..cfg };
        assert!(select_profile(&loud, 23, false).gain <= 1.0);
    }

    #[test]
    fn the_profile_sets_gain_and_speech_speed_only() {
        set_voice_profile(VoiceProfile {
            gain: 0.7,
            speed: 0.9,
        });
        assert_eq!(
            current_voice_profile(),
            VoiceProfile {
                gain: 0.7,
                speed: 0.9
            }
        );
        let s = night_settings(current_voice_profile()).unwrap();
        assert!((s.speed - 0.9).abs() < 1e-6);
        set_voice_profile(VoiceProfile::NORMAL);
        assert!(night_settings(current_voice_profile()).is_none()); // daytime requests are unchanged
        assert_eq!(current_voice_profile(), VoiceProfile::NORMAL);
    }
}

/// Tests that flip the global call speaker gate hold this, so no other test sees the gate open by surprise.
#[cfg(test)]
pub(crate) static CALL_GATE_TEST: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod call_gate_tests {
    use super::*;

    #[test]
    fn a_call_holds_the_local_speaker_silent_but_alarms_still_ring() {
        let _g = CALL_GATE_TEST.lock().unwrap_or_else(|p| p.into_inner());
        set_call_speaker_mute(true, false);
        for k in [LocalSound::Speech, LocalSound::Chime] {
            assert!(!local_output_allowed(k), "{k:?}");
        }
        assert!(
            local_output_allowed(LocalSound::Alarm),
            "alarms ring during a call by default"
        );
        // The real playback functions stop at the gate: no output device is opened (this PC's sound
        // card is never touched while the gate is closed).
        let before = blocked_playbacks();
        play_chime();
        let wav = crate::voice::stt::encode_wav_16k_mono(&[0i16; 1600]);
        play_audio_bytes(wav, "wav").unwrap();
        assert_eq!(blocked_playbacks(), before + 2);
        // `[matrix] call_mute_alarms = true` silences alarms too.
        set_call_speaker_mute(true, true);
        assert!(!local_output_allowed(LocalSound::Alarm));
        play_alarm_tone();
        assert_eq!(blocked_playbacks(), before + 3);
        set_call_speaker_mute(false, false);
        for k in [LocalSound::Speech, LocalSound::Chime, LocalSound::Alarm] {
            assert!(local_output_allowed(k), "{k:?} after the call");
        }
    }

    #[test]
    fn pcm_bytes_are_little_endian() {
        assert_eq!(
            pcm_from_le_bytes(&[0x01, 0x00, 0xff, 0xff, 0x7f]),
            vec![1, -1]
        );
    }
}
