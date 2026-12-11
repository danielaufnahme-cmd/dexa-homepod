use super::*;

#[test]
fn wav_header_is_valid() {
    let samples = [0_i16, 1000, -1000, 32767];
    let wav = encode_wav_16k_mono(&samples);
    assert_eq!(&wav[0..4], b"RIFF");
    assert_eq!(&wav[8..12], b"WAVE");
    assert_eq!(&wav[36..40], b"data");
    assert_eq!(wav.len(), 44 + samples.len() * 2);
    let data_len = u32::from_le_bytes(wav[40..44].try_into().unwrap());
    assert_eq!(data_len, 8);
}

#[test]
fn multipart_body_contains_model_and_wav() {
    let wav = encode_wav_16k_mono(&[1, 2]);
    let body = build_multipart_body(&wav, "BOUND");
    let text = String::from_utf8_lossy(&body);
    assert!(text.contains("--BOUND\r\n"));
    assert!(text.contains("name=\"model_id\"\r\n\r\nscribe_v1"));
    assert!(text.contains("filename=\"audio.wav\""));
    assert!(text.ends_with("--BOUND--\r\n"));
}
