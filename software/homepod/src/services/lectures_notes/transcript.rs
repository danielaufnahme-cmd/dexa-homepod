//! Transcript chunks with timestamps and matching whiteboard photos to note sections.

use super::*;

/// What was said in one audio chunk.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChunkText {
    pub start_s: u64,
    pub len_s: u64,
    pub text: String,
}

/// `[mm:ss] text` lines.
pub fn transcript_with_times(chunks: &[ChunkText]) -> String {
    chunks
        .iter()
        .filter(|c| !c.text.trim().is_empty())
        .map(|c| format!("[{}] {}", fmt_ts(c.start_s), c.text.trim()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The transcript within `radius` seconds of `t_s` (every chunk that overlaps that window).
pub fn confused_window(chunks: &[ChunkText], t_s: u64, radius: u64) -> String {
    let (lo, hi) = (t_s.saturating_sub(radius), t_s + radius);
    chunks
        .iter()
        .filter(|c| c.start_s < hi && c.start_s + c.len_s.max(1) > lo && !c.text.trim().is_empty())
        .map(|c| format!("[{}] {}", fmt_ts(c.start_s), c.text.trim()))
        .collect::<Vec<_>>()
        .join("\n")
}

// ------------------------------------------------------------------ whiteboard photos

/// Which section a board photo taken `photo_t_s` seconds into the class belongs to: the last section that had begun,
/// else the first timed one. `None` = no section has a time (the photo gets a section of its own).
pub fn match_photo_to_section(photo_t_s: u64, sections: &[Section]) -> Option<usize> {
    let timed: Vec<(usize, u64)> = sections
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.t_s.map(|t| (i, t)))
        .collect();
    timed
        .iter()
        .filter(|(_, t)| *t <= photo_t_s)
        .max_by_key(|(_, t)| *t)
        .or_else(|| timed.iter().min_by_key(|(_, t)| *t))
        .map(|(i, _)| *i)
}

/// Seconds into the class for a photo taken at `photo_unix`; `None` when it was taken long before or after the class.
pub fn photo_offset_s(photo_unix: i64, started_unix: i64, duration_s: u64) -> Option<u64> {
    let off = photo_unix - started_unix;
    (off >= -300 && off <= duration_s as i64 + 900).then(|| off.max(0) as u64)
}

/// The capture time of a JPEG from its EXIF `YYYY:MM:DD HH:MM:SS` stamps (the original date comes second, after the
/// file date). Cheap: a scan of the first 128 kB, no EXIF library.
pub fn exif_unix(bytes: &[u8]) -> Option<i64> {
    use chrono::TimeZone;
    let head = &bytes[..bytes.len().min(131_072)];
    if !head.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut stamps = Vec::new();
    let mut i = 0;
    while i + 19 <= head.len() && stamps.len() < 3 {
        let w = &head[i..i + 19];
        let ok = w.iter().enumerate().all(|(k, b)| match k {
            4 | 7 => *b == b':',
            10 => *b == b' ',
            13 | 16 => *b == b':',
            _ => b.is_ascii_digit(),
        });
        if ok {
            stamps.push(String::from_utf8_lossy(w).into_owned());
            i += 19;
        } else {
            i += 1;
        }
    }
    let pick = stamps.get(1).or(stamps.first())?;
    let naive = chrono::NaiveDateTime::parse_from_str(pick, "%Y:%m:%d %H:%M:%S").ok()?;
    chrono::Local
        .from_local_datetime(&naive)
        .single()
        .map(|d| d.timestamp())
}

pub const OCR_SYSTEM: &str = "You read a photo of a classroom whiteboard. Write the equations as LaTeX between $$ and $$, and describe diagrams in one \
short line each. Output only clean, academic content (no people, no chatter). If the photo shows no board, answer with the single word NONE.";
