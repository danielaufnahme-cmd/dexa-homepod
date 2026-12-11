//! WAV chunk writer for meeting recordings.

use super::*;

pub(super) fn wav_header(data_bytes: u32) -> [u8; 44] {
    let mut h = [0u8; 44];
    h[..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(36 + data_bytes).to_le_bytes());
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
    h[22..24].copy_from_slice(&1u16.to_le_bytes()); // mono
    h[24..28].copy_from_slice(&SAMPLE_RATE.to_le_bytes());
    h[28..32].copy_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    h[32..34].copy_from_slice(&2u16.to_le_bytes());
    h[34..36].copy_from_slice(&16u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&data_bytes.to_le_bytes());
    h
}

/// Make the header of a chunk match its real length (after a crash mid-chunk).
pub fn repair_wav(path: &Path) -> Result<u32> {
    let len = std::fs::metadata(path)?.len();
    anyhow::ensure!(len >= 44, "not a WAV chunk");
    let data = (len - 44) as u32 & !1;
    let mut f = std::fs::OpenOptions::new().write(true).open(path)?;
    f.write_all(&wav_header(data))?;
    Ok(data / 2)
}

pub fn chunk_name(index: u32) -> String {
    format!("chunk_{index:04}.wav")
}

/// Writes microphone samples to numbered WAV files, a new one every `chunk_samples`.
/// Samples go to disk as they come, so a crash loses at most a moment of audio.
pub struct ChunkWriter {
    dir: PathBuf,
    chunk_samples: usize,
    index: u32,
    file: Option<std::fs::File>,
    in_chunk: usize,
    total: u64,
}

impl ChunkWriter {
    pub fn new(dir: PathBuf, chunk_samples: usize) -> Result<Self> {
        std::fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            chunk_samples: chunk_samples.max(1),
            index: 0,
            file: None,
            in_chunk: 0,
            total: 0,
        })
    }

    pub fn total_samples(&self) -> u64 {
        self.total
    }

    fn close(&mut self) -> Result<Option<PathBuf>> {
        let Some(mut f) = self.file.take() else {
            return Ok(None);
        };
        f.seek(SeekFrom::Start(0))?;
        f.write_all(&wav_header(self.in_chunk as u32 * 2))?;
        f.sync_all().ok();
        self.in_chunk = 0;
        Ok(Some(self.dir.join(chunk_name(self.index))))
    }

    /// Add samples. Returns the chunks that were completed by them.
    pub fn push(&mut self, mut samples: &[i16]) -> Result<Vec<PathBuf>> {
        let mut closed = Vec::new();
        while !samples.is_empty() {
            if self.file.is_none() {
                self.index += 1;
                let mut f = std::fs::File::create(self.dir.join(chunk_name(self.index)))?;
                f.write_all(&wav_header(0))?;
                self.file = Some(f);
            }
            let take = samples.len().min(self.chunk_samples - self.in_chunk);
            let bytes: Vec<u8> = samples[..take]
                .iter()
                .flat_map(|s| s.to_le_bytes())
                .collect();
            self.file
                .as_mut()
                .expect("chunk file is open")
                .write_all(&bytes)?;
            self.in_chunk += take;
            self.total += take as u64;
            samples = &samples[take..];
            if self.in_chunk >= self.chunk_samples {
                closed.extend(self.close()?);
            }
        }
        Ok(closed)
    }

    /// Close the last, partly filled chunk.
    pub fn finish(&mut self) -> Result<Option<PathBuf>> {
        self.close()
    }
}
