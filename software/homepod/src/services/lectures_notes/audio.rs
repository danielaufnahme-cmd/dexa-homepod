//! Audio side of a lecture: ffmpeg voice recovery, the Deepgram address and zero audio retention.

use super::*;

/// The muffled-mic chain, in this order: rumble filter, presence boost (+5 dB, 2.5-4.5 kHz), noise reduction, loudness.
pub const DSP_FILTER_CHAIN: &str =
    "highpass=f=100,equalizer=f=3500:t=h:w=2000:g=5,afftdn,dynaudnorm";

/// `ffmpeg` arguments that clean one chunk (mono 16 kHz WAV out).
pub fn ffmpeg_dsp_args(input: &Path, output: &Path) -> Vec<String> {
    let mut a: Vec<String> = ["-y", "-hide_banner", "-loglevel", "error", "-i"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    a.push(input.to_string_lossy().into_owned());
    a.extend(
        ["-af", DSP_FILTER_CHAIN, "-ar", "16000", "-ac", "1"]
            .iter()
            .map(|s| s.to_string()),
    );
    a.push(output.to_string_lossy().into_owned());
    a
}

/// Like [`ffmpeg_dsp_args`] for a long file (phone recording, YouTube audio): cleaned and cut into `chunk_s` second WAV
/// chunks in one pass. `out_pattern` is e.g. `audio/chunk_%04d.wav`.
pub fn ffmpeg_import_args(input: &Path, out_pattern: &Path, chunk_s: u32) -> Vec<String> {
    let mut a: Vec<String> = ["-y", "-hide_banner", "-loglevel", "error", "-i"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    a.push(input.to_string_lossy().into_owned());
    a.extend(
        [
            "-vn",
            "-af",
            DSP_FILTER_CHAIN,
            "-ar",
            "16000",
            "-ac",
            "1",
            "-f",
            "segment",
            "-segment_time",
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    a.push(chunk_s.to_string());
    a.extend(
        ["-segment_start_number", "1", "-reset_timestamps", "1"]
            .iter()
            .map(|s| s.to_string()),
    );
    a.push(out_pattern.to_string_lossy().into_owned());
    a
}

// ------------------------------------------------------------------ Deepgram

/// Layer 1 of the filter: Deepgram nova-3 with its own profanity filter, speakers and automatic language (EN/ES/DE/CS).
pub fn deepgram_url() -> String {
    "https://api.deepgram.com/v1/listen?model=nova-3&profanity_filter=true&smart_format=true&diarize=true&detect_language=true&punctuate=true&utterances=true".into()
}

pub fn audio_content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("mp3") => "audio/mpeg",
        Some("m4a" | "mp4" | "aac") => "audio/mp4",
        Some("ogg" | "opus") => "audio/ogg",
        Some("flac") => "audio/flac",
        Some("webm") => "audio/webm",
        _ => "audio/wav",
    }
}

// ------------------------------------------------------------------ zero audio retention

pub(super) const AUDIO_EXTENSIONS: &[&str] = &[
    "wav", "mp3", "m4a", "mp4", "aac", "ogg", "oga", "opus", "flac", "webm", "mkv", "amr", "caf",
    "3gp", "aif", "aiff", "wma",
];

/// Is this an audio (or video-with-sound) file by its ending?
pub fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Delete every audio file below `dir` (any depth). Returns how many were removed. Lecture audio is deleted for good.
pub fn remove_audio_files(dir: &Path) -> usize {
    let mut n = 0;
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            n += remove_audio_files(&path);
        } else if is_audio_file(&path) && std::fs::remove_file(&path).is_ok() {
            n += 1;
        }
    }
    n
}

/// The cleanup of a finished session: all audio below `audio_dir` goes, then the folder itself (whatever is left).
pub fn cleanup(audio_dir: &Path) -> usize {
    let n = remove_audio_files(audio_dir);
    let _ = std::fs::remove_dir_all(audio_dir);
    n
}
