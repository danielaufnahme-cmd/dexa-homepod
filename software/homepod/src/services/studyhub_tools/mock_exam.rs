//! Mock exam: parsing the generated questions and grading the answers.

use super::*;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MockQ {
    pub level: u8,
    pub q: String,
    pub options: Vec<String>,
    pub correct: usize,
    pub explanation: String,
}

/// Title and questions out of the model's JSON, easy to hard. Bad questions are dropped; none left = `None`.
pub fn parse_mock(answer: &str) -> Option<(String, Vec<MockQ>)> {
    let v = parse_object(answer)?;
    let mut qs: Vec<MockQ> = v
        .get("questions")?
        .as_array()?
        .iter()
        .filter_map(|q| {
            let options: Vec<String> = q
                .get("options")?
                .as_array()?
                .iter()
                .filter_map(|o| o.as_str().map(|s| s.trim().to_owned()))
                .filter(|s| !s.is_empty())
                .collect();
            let correct = match q.get("correct")? {
                Value::Number(n) => n.as_u64()? as usize,
                Value::String(s) => {
                    let c = s.trim().chars().next()?.to_ascii_uppercase();
                    if c.is_ascii_digit() {
                        c.to_digit(10)? as usize
                    } else {
                        (c as u8).checked_sub(b'A')? as usize
                    }
                }
                _ => return None,
            };
            let text = str_field(q, "q");
            (options.len() >= 2 && correct < options.len() && !text.is_empty()).then(|| MockQ {
                level: q.get("level").and_then(Value::as_u64).unwrap_or(3).min(9) as u8,
                q: text,
                options,
                correct,
                explanation: str_field(q, "explanation"),
            })
        })
        .collect();
    if qs.is_empty() {
        return None;
    }
    qs.sort_by_key(|q| q.level); // stable: equal levels keep the model's order
    let title = str_field(&v, "title");
    Some((
        if title.is_empty() {
            "Mock exam".into()
        } else {
            title
        },
        qs,
    ))
}

/// (right answers, questions) of a finished or partly answered exam. Unanswered = wrong.
pub fn grade_mock(qs: &[MockQ], answers: &[Option<usize>]) -> (usize, usize) {
    let right = qs
        .iter()
        .zip(answers)
        .filter(|(q, a)| **a == Some(q.correct))
        .count();
    (right, qs.len())
}
