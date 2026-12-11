//! Meeting transcript: utterances, speakers and the Deepgram answer.

use super::*;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Utterance {
    /// 1-based speaker number.
    pub speaker: u32,
    pub text: String,
}

/// Speaker-tagged utterances from a Deepgram answer (words grouped by speaker).
pub fn parse_deepgram(v: &Value) -> Vec<Utterance> {
    let alt = &v["results"]["channels"][0]["alternatives"][0];
    let mut out: Vec<Utterance> = Vec::new();
    for w in alt["words"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
        let word = w["punctuated_word"]
            .as_str()
            .or_else(|| w["word"].as_str())
            .unwrap_or("");
        if word.is_empty() {
            continue;
        }
        let speaker = w["speaker"].as_u64().unwrap_or(0) as u32 + 1;
        match out.last_mut() {
            Some(last) if last.speaker == speaker => {
                last.text.push(' ');
                last.text.push_str(word);
            }
            _ => out.push(Utterance {
                speaker,
                text: word.to_owned(),
            }),
        }
    }
    if out.is_empty() {
        if let Some(t) = alt["transcript"]
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            out.push(Utterance {
                speaker: 1,
                text: t.to_owned(),
            });
        }
    }
    out
}

/// "Speaker 1: …" lines; neighbours by the same speaker are joined.
pub fn assemble_transcript(chunks: &[Vec<Utterance>], names: &BTreeMap<String, String>) -> String {
    let mut lines: Vec<(u32, String)> = Vec::new();
    for u in chunks.iter().flatten() {
        match lines.last_mut() {
            Some((speaker, text)) if *speaker == u.speaker => {
                text.push(' ');
                text.push_str(&u.text);
            }
            _ => lines.push((u.speaker, u.text.clone())),
        }
    }
    lines
        .into_iter()
        .map(|(speaker, text)| {
            let label = format!("Speaker {speaker}");
            format!("{}: {text}", names.get(&label).unwrap_or(&label))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Replace a speaker label everywhere in `text`, whole labels only ("Speaker 1" is not "Speaker 10").
pub fn rename_in(text: &str, from: &str, to: &str) -> String {
    if from.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(from) {
        let after = &rest[at + from.len()..];
        let before_ok = rest[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        let after_ok = after.chars().next().is_none_or(|c| !c.is_alphanumeric());
        out.push_str(&rest[..at]);
        out.push_str(if before_ok && after_ok { to } else { from });
        rest = after;
    }
    out.push_str(rest);
    out
}
