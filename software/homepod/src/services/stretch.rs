//! WAV helpers for speech audio the app itself holds (meeting recordings): 16-bit PCM in, a mono WAV out.
//!
//! (The pitch-preserving speed change that also lived here was removed with the playback speed setting;
//! see delete/removed-r5/REMOVED.md.)

/// 16-bit little-endian PCM bytes to f32 samples.
pub fn pcm16_to_f32(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b) as f32 / 32768.0)
        .collect()
}

/// A mono 16-bit WAV file from f32 samples.
pub fn wav_mono16(rate: u32, samples: &[f32]) -> Vec<u8> {
    let data_len = samples.len() as u32 * 2;
    let mut v = Vec::with_capacity(44 + data_len as usize);
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + data_len).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&rate.to_le_bytes());
    v.extend_from_slice(&(rate * 2).to_le_bytes());
    v.extend_from_slice(&2u16.to_le_bytes());
    v.extend_from_slice(&16u16.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        v.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn sine(rate: u32, hz: f32, secs: f32) -> Vec<f32> {
        (0..(rate as f32 * secs) as usize)
            .map(|i| (2.0 * PI * hz * i as f32 / rate as f32).sin() * 0.5)
            .collect()
    }

    #[test]
    fn wav_round_trip() {
        let x = sine(16_000, 440.0, 0.1);
        let wav = wav_mono16(16_000, &x);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(wav.len(), 44 + x.len() * 2);
        let back = pcm16_to_f32(&wav[44..]);
        assert!(back.iter().zip(&x).all(|(a, b)| (a - b).abs() < 1e-3));
    }
}
