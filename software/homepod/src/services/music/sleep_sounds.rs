//! Generated sleep sounds (white noise, rain ...): synthesis and WAV encoding.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SleepSoundKind {
    Rain,
    BrownNoise,
    WhiteNoise,
    Ocean,
    Forest,
}

impl SleepSoundKind {
    pub fn parse(raw: &str) -> Result<Self> {
        let s = raw.trim().to_lowercase().replace(['-', ' '], "_");
        match s.as_str() {
            "rain" | "rain_sounds" | "rainstorm" => Ok(Self::Rain),
            "brown" | "brown_noise" | "brownnoise" => Ok(Self::BrownNoise),
            "white" | "white_noise" | "whitenoise" => Ok(Self::WhiteNoise),
            "ocean" | "ocean_waves" | "waves" | "sea" => Ok(Self::Ocean),
            "forest" | "rainforest" | "woods" | "nature" => Ok(Self::Forest),
            _ => anyhow::bail!(
                "Unknown sleep sound '{raw}'. Supported: rain, brown_noise, white_noise, ocean, forest."
            ),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rain => "rain",
            Self::BrownNoise => "brown_noise",
            Self::WhiteNoise => "white_noise",
            Self::Ocean => "ocean",
            Self::Forest => "forest",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Rain => "Rain",
            Self::BrownNoise => "Brown Noise",
            Self::WhiteNoise => "White Noise",
            Self::Ocean => "Ocean Waves",
            Self::Forest => "Forest",
        }
    }
}

/// Generate a loopable 8-second 16-bit mono WAV file into `dir/sleep_<kind>.wav`.
pub fn ensure_sleep_wav(dir: &PathBuf, kind: SleepSoundKind) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("sleep_{}.wav", kind.as_str()));
    if path.exists()
        && std::fs::metadata(&path)
            .map(|m| m.len() > 44)
            .unwrap_or(false)
    {
        return Ok(path);
    }
    let pcm = synthesize_sleep_pcm(kind, SLEEP_SAMPLE_RATE, SLEEP_LOOP_SECS);
    let wav = encode_wav_mono_i16(SLEEP_SAMPLE_RATE, &pcm);
    let tmp = path.with_extension("wav.tmp");
    std::fs::write(&tmp, wav).context("write sleep wav")?;
    std::fs::rename(tmp, &path)?;
    Ok(path)
}

pub fn synthesize_sleep_pcm(kind: SleepSoundKind, sample_rate: u32, seconds: usize) -> Vec<i16> {
    let total = sample_rate as usize * seconds;
    let mut buf = vec![0.0_f32; total];
    let mut rng: u64 = 0x9E37_79B9_7F4A_7C15 ^ (kind as u64 + 1);

    let mut next_f32 = || -> f32 {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        let bits = ((rng >> 40) as f32) / ((1u32 << 24) as f32);
        bits * 2.0 - 1.0
    };

    match kind {
        SleepSoundKind::WhiteNoise => {
            let mut lp = 0.0_f32;
            for s in &mut buf {
                let w = next_f32() * 0.22;
                lp = lp * 0.35 + w * 0.65;
                *s = lp;
            }
        }
        SleepSoundKind::BrownNoise => {
            let mut y = 0.0_f32;
            for s in &mut buf {
                y = (y + 0.03 * next_f32()) * 0.985;
                *s = (y * 1.8).clamp(-0.6, 0.6);
            }
        }
        SleepSoundKind::Rain => {
            let mut bed = 0.0_f32;
            let mut drop = 0.0_f32;
            for s in &mut buf {
                let w = next_f32();
                bed = bed * 0.88 + w * 0.12;
                if w > 0.992 {
                    drop += 0.28 * next_f32();
                }
                drop *= 0.975;
                *s = (bed * 0.45 + drop).clamp(-0.7, 0.7);
            }
        }
        SleepSoundKind::Ocean => {
            let mut bed = 0.0_f32;
            let freq = 1.0 / seconds as f32; // exact integer cycles per loop
            for (i, s) in buf.iter_mut().enumerate() {
                let t = i as f32 / sample_rate as f32;
                let swell =
                    0.25 + 0.75 * (0.5 + 0.5 * (2.0 * std::f32::consts::PI * freq * t).sin());
                bed = bed * 0.94 + next_f32() * 0.06;
                *s = (bed * swell * 1.4).clamp(-0.7, 0.7);
            }
        }
        SleepSoundKind::Forest => {
            let mut wind = 0.0_f32;
            let mut chirp_phase = 0.0_f32;
            let mut chirp_env = 0.0_f32;
            for (i, s) in buf.iter_mut().enumerate() {
                let t = i as f32 / sample_rate as f32;
                let breeze = 0.4
                    + 0.6 * (0.5 + 0.5 * (2.0 * std::f32::consts::PI * (t / seconds as f32)).sin());
                let w = next_f32();
                wind = wind * 0.92 + w * 0.08;
                if w > 0.9985 && chirp_env < 0.01 {
                    chirp_env = 0.14;
                }
                chirp_phase += 2.0 * std::f32::consts::PI * 2600.0 / sample_rate as f32;
                let chirp = chirp_phase.sin() * chirp_env;
                chirp_env *= 0.9992;
                *s = (wind * breeze * 0.65 + chirp).clamp(-0.65, 0.65);
            }
        }
    }

    // Crossfade last 0.2s with first 0.2s for seamless looping.
    let fade = (sample_rate as usize / 5).min(total / 4);
    for i in 0..fade {
        let a = i as f32 / fade as f32;
        let tail_idx = total - fade + i;
        let mixed = buf[tail_idx] * (1.0 - a) + buf[i] * a;
        buf[i] = mixed;
    }

    buf.into_iter()
        .map(|s| (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)
        .collect()
}

pub fn encode_wav_mono_i16(sample_rate: u32, samples: &[i16]) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36 + data_bytes;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}
