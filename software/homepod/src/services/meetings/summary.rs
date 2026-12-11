//! Meeting summary: the model prompt and parsing of the structured answer.

use super::*;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Summary {
    pub title: String,
    pub language: String,
    pub key_points: Vec<String>,
    pub decisions: Vec<String>,
    pub action_items: Vec<String>,
}

pub(super) const SUMMARY_SYSTEM: &str = "You summarize recorded meetings and conversations from a speaker-tagged transcript. \
Use only what was said; never invent names, numbers, dates or decisions. Speaker numbers restart about every \
45 seconds of audio, so the same person may appear under different numbers: rely on what is said, not on the number. \
Write in the main language of the conversation.";

/// "12:05" style time of a bookmark.
pub(super) fn moment_clock(s: u64) -> String {
    format!("{}:{:02}", s / 60, s % 60)
}

pub(super) fn summary_prompt(
    transcript: &str,
    participants: &[String],
    moments: &[u64],
    language: &str,
) -> String {
    let mut hint = if participants.is_empty() {
        String::new()
    } else {
        format!(
            "People seen by the camera during the meeting: {}.\n\n",
            participants.join(", ")
        )
    };
    if !moments.is_empty() {
        let times: Vec<String> = moments.iter().map(|&m| moment_clock(m)).collect();
        hint.push_str(&format!(
            "The user marked these moments (minutes:seconds from the start of the recording) as \"Important Moment\": {}. \
             List what was said or decided around each of these moments FIRST in key_points, each starting with \"★ \" and its time.\n\n",
            times.join(", ")
        ));
    }
    format!(
        "{hint}Transcript:\n{transcript}\n\nAnswer with ONE JSON object and nothing else:\n\
         {{\"title\": \"Short descriptive title\", \"language\": \"en|de|cs\", \"key_points\": [\"...\"], \
         \"decisions\": [\"...\"], \"action_items\": [\"...\"]}}\n\
         Use at most 8 key points. An action item names who does what (and by when, if said). \
         Use empty lists when there were no decisions or action items.\n\
         Write the summary in {lang}: the title, every key point, decision and action item, regardless of the spoken language.",
        lang = language_name(language)
    )
}

/// Read Claude's answer: the JSON object, with or without a code fence or words around it.
pub fn parse_summary(answer: &str) -> Result<Summary> {
    let (start, end) = (
        answer.find('{').context("no JSON in the answer")?,
        answer.rfind('}').context("no JSON in the answer")?,
    );
    anyhow::ensure!(end > start, "no JSON in the answer");
    let v: Value =
        serde_json::from_str(&answer[start..=end]).context("the summary is not valid JSON")?;
    let list = |key: &str| -> Vec<String> {
        v[key]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    };
    let title = v["title"].as_str().unwrap_or("").trim().to_owned();
    anyhow::ensure!(!title.is_empty(), "the summary has no title");
    Ok(Summary {
        title,
        language: v["language"].as_str().unwrap_or("").trim().to_lowercase(),
        key_points: list("key_points"),
        decisions: list("decisions"),
        action_items: list("action_items"),
    })
}

pub fn format_duration(s: u64) -> String {
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

pub fn summary_markdown(meta: &Meta, s: &Summary) -> String {
    let mut md = format!(
        "# {}\n\n- Date: {}\n- Duration: {}\n",
        s.title,
        meta.date,
        format_duration(meta.duration_s)
    );
    if !meta.participants.is_empty() {
        md.push_str(&format!(
            "- Participants: {}\n",
            meta.participants.join(", ")
        ));
    }
    for (heading, items) in [
        ("Key points", &s.key_points),
        ("Decisions", &s.decisions),
        ("Action items", &s.action_items),
    ] {
        md.push_str(&format!("\n## {heading}\n\n"));
        if items.is_empty() {
            md.push_str("None.\n");
        }
        for item in items {
            md.push_str(&format!(
                "- {}{item}\n",
                if heading == "Action items" {
                    "[ ] "
                } else {
                    ""
                }
            ));
        }
    }
    md
}
