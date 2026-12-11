//! Mistake journal: parsing a mistake out of a model answer.

use super::*;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Mistake {
    pub date: String,
    pub subject: String,
    pub category: String,
    pub problem: String,
    pub tip: String,
}

/// Subject, category, problem and tip from the vision answer. A category is required.
pub fn parse_mistake(answer: &str, today: &str) -> Option<Mistake> {
    let v = parse_object(answer)?;
    let category = str_field(&v, "category");
    if category.is_empty() {
        return None;
    }
    let subject = str_field(&v, "subject");
    Some(Mistake {
        date: today.into(),
        subject: if subject.is_empty() {
            "Other".into()
        } else {
            subject
        },
        category,
        problem: str_field(&v, "problem"),
        tip: str_field(&v, "tip"),
    })
}

impl Mistake {
    pub fn line(&self) -> String {
        format!(
            "{} {}: {}{}",
            self.date,
            self.subject,
            self.category,
            if self.problem.is_empty() {
                String::new()
            } else {
                format!(" — {}", self.problem)
            }
        )
    }
}
