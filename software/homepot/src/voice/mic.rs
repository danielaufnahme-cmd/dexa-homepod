//! Single microphone owner via `cpal`, resampling to 16 kHz mono i16 10 ms frames
//! and providing energy-based VAD utterance recording.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use tokio::sync::broadcast;

pub const TARGET_RATE: u32 = 16_000;
pub const FRAME_SAMPLES: usize = 160; // 10 ms at 16 kHz
pub const PREROLL_FRAMES: usize = 30; // 0.3 s pre-roll
pub const SILENCE_HANGOVER_FRAMES: usize = 110; // 1.1 s trailing silence
pub const MAX_UTTERANCE_FRAMES: usize = 1_500; // 15.0 s max
pub const ONSET_TIMEOUT_FRAMES: usize = 500; // 5.0 s waiting for speech onset

pub type MicFrame = Arc<[i16; FRAME_SAMPLES]>;

/// Handle to the single microphone capture thread.
pub struct MicHandle {
    tx: broadcast::Sender<MicFrame>,
    stop: Arc<AtomicBool>,
}

impl MicHandle {
    pub fn start() -> Self {
        let (tx, _) = broadcast::channel(256);
        let stop = Arc::new(AtomicBool::new(false));
        let tx_bg = tx.clone();
        let stop_bg = stop.clone();

        std::thread::Builder::new()
            .name("homepot-mic".into())
            .spawn(move || run_capture_thread(tx_bg, stop_bg))
            .expect("spawn mic thread");

        Self { tx, stop }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<MicFrame> {
        self.tx.subscribe()
    }
}

impl Drop for MicHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Streaming downmix + linear resampler to 16 kHz mono i16, emitting 160-sample frames.
pub struct MonoResampler {
    in_rate: u32,
    channels: usize,
    phase: f64,
    prev_sample: f32,
    has_prev: bool,
    buf: Vec<i16>,
}

impl MonoResampler {
    pub fn new(in_rate: u32, channels: u16) -> Self {
        Self {
            in_rate: in_rate.max(1),
            channels: (channels as usize).max(1),
            phase: 0.0,
            prev_sample: 0.0,
            has_prev: false,
            buf: Vec::with_capacity(FRAME_SAMPLES * 2),
        }
    }

    /// Push interleaved `f32` samples in `[-1.0, 1.0]` and invoke `on_frame` for every 160-sample output frame.
    pub fn push_f32<F: FnMut(MicFrame)>(&mut self, interleaved: &[f32], mut on_frame: F) {
        let ch = self.channels;
        if interleaved.len() < ch {
            return;
        }
        let step = self.in_rate as f64 / TARGET_RATE as f64;
        for frame in interleaved.chunks_exact(ch) {
            let mono = if ch == 1 {
                frame[0]
            } else {
                frame.iter().copied().sum::<f32>() / (ch as f32)
            };
            if self.in_rate == TARGET_RATE {
                self.push_sample(mono, &mut on_frame);
                continue;
            }
            if !self.has_prev {
                self.prev_sample = mono;
                self.has_prev = true;
                continue;
            }
            while self.phase < 1.0 {
                let interp = self.prev_sample + (mono - self.prev_sample) * (self.phase as f32);
                self.push_sample(interp, &mut on_frame);
                self.phase += step;
            }
            self.phase -= 1.0;
            self.prev_sample = mono;
        }
    }

    fn push_sample<F: FnMut(MicFrame)>(&mut self, sample: f32, on_frame: &mut F) {
        let clamped = (sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
        self.buf.push(clamped);
        if self.buf.len() == FRAME_SAMPLES {
            let mut arr = [0_i16; FRAME_SAMPLES];
            arr.copy_from_slice(&self.buf);
            self.buf.clear();
            on_frame(Arc::new(arr));
        }
    }
}

fn run_capture_thread(tx: broadcast::Sender<MicFrame>, stop: Arc<AtomicBool>) {
    let host = cpal::default_host();
    let Some(device) = host.default_input_device() else {
        tracing::warn!("no microphone input device available; sleeping");
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(250));
        }
        return;
    };

    let supported = match device.default_input_config() {
        Ok(cfg) => cfg,
        Err(e) => {
            tracing::warn!("failed to query default input config: {e}; sleeping");
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(250));
            }
            return;
        }
    };

    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let resampler = Arc::new(std::sync::Mutex::new(MonoResampler::new(
        config.sample_rate.0,
        config.channels,
    )));
    let err_flag = Arc::new(AtomicBool::new(false));
    let err_cb_flag = err_flag.clone();

    let err_fn = move |err| {
        tracing::warn!("microphone stream error: {err}");
        err_cb_flag.store(true, Ordering::Relaxed);
    };

    let build_res = match sample_format {
        SampleFormat::F32 => {
            let res = resampler.clone();
            let tx_c = tx.clone();
            device.build_input_stream(
                &config,
                move |data: &[f32], _| {
                    if let Ok(mut r) = res.lock() {
                        r.push_f32(data, |f| {
                            let _ = tx_c.send(f);
                        });
                    }
                },
                err_fn,
                None,
            )
        }
        SampleFormat::I16 => {
            let res = resampler.clone();
            let tx_c = tx.clone();
            device.build_input_stream(
                &config,
                move |data: &[i16], _| {
                    let floats: Vec<f32> = data.iter().map(|&s| s as f32 / 32_768.0).collect();
                    if let Ok(mut r) = res.lock() {
                        r.push_f32(&floats, |f| {
                            let _ = tx_c.send(f);
                        });
                    }
                },
                err_fn,
                None,
            )
        }
        SampleFormat::U16 => {
            let res = resampler.clone();
            let tx_c = tx.clone();
            device.build_input_stream(
                &config,
                move |data: &[u16], _| {
                    let floats: Vec<f32> = data
                        .iter()
                        .map(|&s| (s as f32 - 32_768.0) / 32_768.0)
                        .collect();
                    if let Ok(mut r) = res.lock() {
                        r.push_f32(&floats, |f| {
                            let _ = tx_c.send(f);
                        });
                    }
                },
                err_fn,
                None,
            )
        }
        other => {
            tracing::warn!("unsupported microphone sample format: {other:?}; sleeping");
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(250));
            }
            return;
        }
    };

    let stream = match build_res {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("failed to open microphone stream: {e}; sleeping");
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(250));
            }
            return;
        }
    };

    if let Err(e) = stream.play() {
        tracing::warn!("failed to start microphone stream: {e}; sleeping");
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(250));
        }
        return;
    }

    tracing::info!(
        "microphone opened ({} Hz, {} ch, {:?}) -> 16000 Hz mono",
        config.sample_rate.0,
        config.channels,
        sample_format
    );

    while !stop.load(Ordering::Relaxed) && !err_flag.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub fn frame_rms(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
    (sum_sq / samples.len() as f64).sqrt() as f32
}

/// Record one spoken utterance using RMS VAD with 0.3s pre-roll, ~1.1s trailing silence, and 15s cap.
/// Returns an empty vector if no speech onset occurs within `ONSET_TIMEOUT_FRAMES`.
pub async fn record_utterance(
    mut rx: broadcast::Receiver<MicFrame>,
    vad_rms_threshold: f32,
) -> Vec<i16> {
    let mut recorder = VadRecorder::new(vad_rms_threshold);
    loop {
        match tokio::time::timeout(Duration::from_millis(500), rx.recv()).await {
            Ok(Ok(frame)) => {
                if let Some(done) = recorder.push(&frame) {
                    return done;
                }
            }
            Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
            Ok(Err(broadcast::error::RecvError::Closed)) => return recorder.finish(),
            Err(_) => {
                // No mic frames arriving (e.g. no audio device); return empty cleanly.
                return recorder.finish();
            }
        }
    }
}

/// Pure state machine for VAD utterance recording (testable without audio hardware).
pub struct VadRecorder {
    threshold: f32,
    preroll: VecDeque<[i16; FRAME_SAMPLES]>,
    recorded: Vec<i16>,
    speech_started: bool,
    onset_streak: usize,
    wait_frames: usize,
    active_frames: usize,
    silence_frames: usize,
}

impl VadRecorder {
    pub fn new(threshold: f32) -> Self {
        Self {
            threshold: threshold.max(50.0),
            preroll: VecDeque::with_capacity(PREROLL_FRAMES + 1),
            recorded: Vec::new(),
            speech_started: false,
            onset_streak: 0,
            wait_frames: 0,
            active_frames: 0,
            silence_frames: 0,
        }
    }

    /// Push one 10 ms frame. Returns `Some(samples)` when recording completes.
    pub fn push(&mut self, frame: &[i16; FRAME_SAMPLES]) -> Option<Vec<i16>> {
        let rms = frame_rms(frame);
        let is_speech = rms >= self.threshold;

        if !self.speech_started {
            if self.preroll.len() >= PREROLL_FRAMES {
                self.preroll.pop_front();
            }
            self.preroll.push_back(*frame);
            self.wait_frames += 1;

            if is_speech {
                self.onset_streak += 1;
                if self.onset_streak >= 3 {
                    self.speech_started = true;
                    for pre in self.preroll.drain(..) {
                        self.recorded.extend_from_slice(&pre);
                        self.active_frames += 1;
                    }
                    self.silence_frames = 0;
                }
            } else {
                self.onset_streak = 0;
            }

            if !self.speech_started && self.wait_frames >= ONSET_TIMEOUT_FRAMES {
                return Some(Vec::new());
            }
            return None;
        }

        self.recorded.extend_from_slice(frame);
        self.active_frames += 1;
        if is_speech {
            self.silence_frames = 0;
        } else {
            self.silence_frames += 1;
        }

        if self.silence_frames >= SILENCE_HANGOVER_FRAMES
            || self.active_frames >= MAX_UTTERANCE_FRAMES
        {
            return Some(std::mem::take(&mut self.recorded));
        }
        None
    }

    pub fn finish(self) -> Vec<i16> {
        if self.speech_started {
            self.recorded
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_48k_stereo_to_16k_mono_frame_count() {
        let mut r = MonoResampler::new(48_000, 2);
        // 48000 Hz * 0.1s * 2 ch = 9600 interleaved samples -> ~10 frames of 160 samples at 16 kHz.
        let input = vec![0.25_f32; 9_600];
        let mut frames = Vec::new();
        r.push_f32(&input, |f| frames.push(f));
        assert!(
            (9..=10).contains(&frames.len()),
            "got {} frames",
            frames.len()
        );
        assert!(frames[0].iter().all(|&s| (s - 8_192).abs() < 32));
    }

    #[test]
    fn vad_captures_preroll_speech_and_stops_on_hangover() {
        let mut vad = VadRecorder::new(400.0);
        let quiet = [10_i16; FRAME_SAMPLES];
        let speech = [2_000_i16; FRAME_SAMPLES];

        // 15 quiet frames -> buffered in preroll
        for _ in 0..15 {
            assert!(vad.push(&quiet).is_none());
        }
        // 20 speech frames -> triggers onset (keeps 15 preroll + remaining speech)
        for _ in 0..20 {
            assert!(vad.push(&speech).is_none());
        }
        // 110 silent frames -> finishes at hangover
        let mut result = None;
        for _ in 0..115 {
            if let Some(pcm) = vad.push(&quiet) {
                result = Some(pcm);
                break;
            }
        }
        let pcm = result.expect("expected VAD to finish after silence hangover");
        assert!(pcm.len() >= (15 + 20 + SILENCE_HANGOVER_FRAMES - 3) * FRAME_SAMPLES);
    }

    #[test]
    fn vad_times_out_on_pure_silence() {
        let mut vad = VadRecorder::new(400.0);
        let quiet = [0_i16; FRAME_SAMPLES];
        let mut done = None;
        for _ in 0..ONSET_TIMEOUT_FRAMES {
            if let Some(pcm) = vad.push(&quiet) {
                done = Some(pcm);
                break;
            }
        }
        assert_eq!(done, Some(Vec::new()));
    }
}
