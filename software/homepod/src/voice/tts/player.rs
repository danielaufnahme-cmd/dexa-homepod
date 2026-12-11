//! Audio output: decoding MP3 or raw PCM and playing it through `cpal` with the EQ applied.

use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc as std_mpsc, Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymErr;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use super::eq::EqState;
use super::gate::{local_output_allowed, LocalSound, BLOCKED_PLAYBACKS};
use super::profile::{current_eq_preset, EqPreset, SOFT_GAIN_PCT, VOICE_GAIN_PCT};
use super::source::ChannelMediaSource;

/// Output audio sink wrapping `cpal` with linear resampling and channel adaptation.
pub(super) struct AudioSink {
    queue: Arc<Mutex<VecDeque<f32>>>,
    finished: Arc<AtomicBool>,
    out_rate: u32,
    out_channels: usize,
    _stream: cpal::Stream,
}

impl AudioSink {
    /// The single entry to the local speaker: every TTS, chime, tone and clip passes here.
    pub(super) fn open(kind: LocalSound) -> Option<Self> {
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
    pub(super) fn push_resampled(&self, samples: &[f32], in_rate: u32, in_channels: usize) {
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

    pub(super) fn drain(&self) {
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

pub(super) fn decode_and_play_mp3(rx: std_mpsc::Receiver<Vec<u8>>) -> Result<()> {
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
