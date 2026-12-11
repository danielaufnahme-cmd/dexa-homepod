//! The school hub tiles: launcher and fallback tiles, knob wake-up and the hub front.

use crate::services::schooltypes::HubTile;
use crate::ui::{HubTileUi, MainWindow, School};
use slint::ComponentHandle;

use super::format::{model, ss};

/// What a hardware key does in the text field.
#[derive(Debug, PartialEq)]
pub enum PhysKey {
    Insert(String),
    Back,
    Enter,
    Escape,
    /// Arrows, function keys, modifiers: not ours.
    Other,
}

pub fn phys_key(text: &str) -> PhysKey {
    match text {
        "\u{8}" | "\u{7f}" => PhysKey::Back,
        "\n" | "\r" => PhysKey::Enter,
        "\u{1b}" => PhysKey::Escape,
        t if !t.is_empty()
            && t.chars()
                .all(|c| !c.is_control() && !('\u{f700}'..='\u{f8ff}').contains(&c)) =>
        {
            PhysKey::Insert(t.to_string())
        }
        _ => PhysKey::Other,
    }
}

/// The launcher when the service has no list (yet): Ask, Search and the 18 tools.
pub fn fallback_tiles() -> Vec<HubTile> {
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

fn launcher_tiles() -> Vec<HubTile> {
    crate::services::state()
        .map(|st| st.hub.tiles())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(fallback_tiles)
}

pub(super) fn set_tiles(w: &MainWindow) {
    let tiles = launcher_tiles()
        .into_iter()
        .map(|t| HubTileUi {
            id: ss(t.id),
            label: ss(t.label),
            hint: ss(t.hint),
        })
        .collect();
    w.global::<School>().set_tiles(model(tiles));
}

/// Open the Study Hub front page, scrolled to the top (Ask Dexa bar and Record Class in sight).
pub fn show_hub_front(w: &MainWindow) {
    let s = w.global::<School>();
    set_tiles(w);
    s.set_ask_open(false);
    s.set_kb_open(false);
    s.set_hub_open(true);
    s.set_hub_rev(s.get_hub_rev().wrapping_add(1));
}

/// The knob woke the screen: in School Carry Mode the Study Hub front page is what is wanted.
pub fn knob_woke(w: &MainWindow) {
    if crate::services::school::carry_kind() == crate::services::school::CarryKind::School {
        show_hub_front(w);
    }
}
