//! Language Tutor mode (#17): gentle practice in English, German or Czech.
//!
//! While the tutor is on, each thing the user says is answered by Claude as a tutor: a short
//! reply in the practised language, a gentle correction when one is needed, and a translation.
//! The three texts go to the caption card on the screen; only the reply is spoken.

use anyhow::Result;
use serde_json::Value;

use crate::config::Config;
use crate::voice::{claude, VoiceConfig};

pub const LANGUAGES: [(&str, &str); 3] = [("en", "English"), ("de", "German"), ("cs", "Czech")];

/// "de", "german", "Deutsch", "němčina" … -> "German".
pub fn language_name(raw: &str) -> Option<&'static str> {
    let r = raw.trim().to_lowercase();
    Some(match r.as_str() {
        "en" | "english" | "englisch" | "anglictina" | "angličtina" => "English",
        "de" | "german" | "deutsch" | "nemcina" | "němčina" => "German",
        "cs" | "cz" | "czech" | "tschechisch" | "cestina" | "čeština" => "Czech",
        _ => return None,
    })
}

/// The language named somewhere in a spoken phrase ("practice german with me").
pub fn language_in(phrase: &str) -> Option<&'static str> {
    phrase.split_whitespace().find_map(language_name)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TutorReply {
    /// What the learner said, written correctly in the practised language.
    pub heard: String,
    /// One gentle sentence about the mistake, "" when there was none.
    pub correction: String,
    /// The reply translated to the learner's own language.
    pub translation: String,
    /// What the tutor says next, in the practised language.
    pub reply: String,
}

pub fn system_prompt(lang: &str) -> String {
    format!(
        "You are a warm, patient {lang} conversation tutor on a small smart speaker. The learner practises \
         speaking {lang}; their speech arrives as text and may contain mistakes or words from another language.\n\
         Answer with ONE JSON object and nothing else:\n\
         {{\"heard\": what the learner meant, written in correct {lang},\n \
         \"correction\": one short, kind sentence in English about the most important mistake, or \"\" if it was fine,\n \
         \"reply\": your answer in simple {lang}, at most two short sentences, ending with an easy question to keep talking,\n \
         \"translation\": your reply translated into English (into German if the learner is practising English)}}\n\
         Never mock mistakes. Keep the level easy unless the learner speaks fluently."
    )
}

/// Read the tutor's JSON answer. An answer that is not JSON is spoken as it is.
pub fn parse_reply(answer: &str) -> TutorReply {
    let json = match (answer.find('{'), answer.rfind('}')) {
        (Some(a), Some(b)) if b > a => serde_json::from_str::<Value>(&answer[a..=b]).ok(),
        _ => None,
    };
    let Some(v) = json else {
        return TutorReply {
            reply: answer.trim().to_owned(),
            ..Default::default()
        };
    };
    let field = |key: &str| {
        v.get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned()
    };
    TutorReply {
        heard: field("heard"),
        correction: field("correction"),
        translation: field("translation"),
        reply: field("reply"),
    }
}

pub async fn turn(
    http: &reqwest::Client,
    config: &Config,
    vcfg: &VoiceConfig,
    lang: &str,
    heard: &str,
) -> Result<TutorReply> {
    let answer = claude::simple_text(http, config, vcfg, &system_prompt(lang), heard, 400).await?;
    let mut reply = parse_reply(&answer);
    if reply.heard.is_empty() {
        reply.heard = heard.trim().to_owned();
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_are_recognized_in_three_languages() {
        assert_eq!(language_name("DE"), Some("German"));
        assert_eq!(language_name("čeština"), Some("Czech"));
        assert_eq!(language_name("klingon"), None);
        assert_eq!(language_in("practice german with me"), Some("German"));
        assert_eq!(language_in("start the language tutor"), None);
        assert!(system_prompt("Czech").contains("simple Czech"));
    }

    #[test]
    fn tutor_answers_are_parsed() {
        let r = parse_reply("```json\n{\"heard\":\"Ich habe einen Hund.\",\"correction\":\"Say 'einen Hund', not 'ein Hund'.\",\"reply\":\"Schön! Wie heißt dein Hund?\",\"translation\":\"Nice! What is your dog called?\"}\n```");
        assert_eq!(r.heard, "Ich habe einen Hund.");
        assert!(r.correction.starts_with("Say 'einen Hund'"));
        assert_eq!(r.reply, "Schön! Wie heißt dein Hund?");
        assert_eq!(parse_reply("Hallo!").reply, "Hallo!");
    }
}
