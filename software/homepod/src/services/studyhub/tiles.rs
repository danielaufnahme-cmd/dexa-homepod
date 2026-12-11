//! The Study Hub launcher tiles in spec order.

use crate::services::schooltypes::HubTile;

/// The Study Hub launcher tiles in spec order, with Ask Dexa and Ask My Classes first.
pub fn tile_list() -> Vec<HubTile> {
    let t = |id: &str, label: &str, hint: &str| HubTile {
        id: id.into(),
        label: label.into(),
        hint: hint.into(),
    };
    vec![
        t("ask", "Ask Dexa", "Type a question about your class"),
        t("search", "Ask My Classes", "Search every note of the year"),
        t(
            "feynman",
            "Teach It Back",
            "Explain a concept, find the gaps",
        ),
        t("mistakes", "Mistake Journal", "Photo of a missed problem"),
        t("mock", "Mock Exam", "Timed exam, easy to hard"),
        t("socratic", "Hints Only", "Homework help without spoilers"),
        t("oral", "Oral Exam", "Timed Q&A with follow-ups"),
        t("planner", "Study Planner", "20-minute daily review blocks"),
        t("recap", "Pre-Sleep Recap", "5 key facts of today"),
        t(
            "notebook",
            "Notebook to Markdown",
            "Handwriting to Markdown + LaTeX",
        ),
        t(
            "diagram",
            "Diagram Step-Through",
            "Circuit or chart, step by step",
        ),
        t("reader", "Reading Companion", "Quick question, no phone"),
        t("essay", "Essay Outliner", "Outline + devil's advocate"),
        t("cite", "Citation Formatter", "ISBN to APA, IEEE, BibTeX"),
        t("balance", "Subject Balance", "Radar-verified study minutes"),
        t("drill", "Formula Drill", "2 minutes of formulas and units"),
        t(
            "reference",
            "STEM Reference",
            "Periodic table, constants, tables",
        ),
        t("algo", "Algorithm Drill", "Approach, edge cases, Big-O"),
        t("vocab", "Words I Looked Up", "Your saved EN/DE/CS/ES words"),
        t("rsvp", "Speed Reader", "200 to 600 WPM on the knob"),
    ]
}
