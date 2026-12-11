//! Tests of `school`.
//!
//! The suite test is one long scenario on a single window; `fixture` builds it and each file runs one stretch.

mod ask_steps;
mod carry_steps;
mod class_steps;
mod fixture;
mod hub_steps;

use super::super::tools::ToolsUi;
use super::super::tools_demo as demo;
use super::*;
use crate::services::schooltypes::{
    CarryView, HubBlock, HubChip, HubScreen, LectureView, SchoolView,
};
use crate::ui::{HubBlockUi, School};
use slint::platform::WindowEvent;
use slint::ComponentHandle;
use slint::Model;
use std::cell::RefCell;

#[test]
fn formulas_become_readable() {
    assert_eq!(pretty_formula(r"\frac{a}{b}"), "(a)/(b)");
    assert_eq!(pretty_formula(r"x^2 + y^{2}"), "x² + y²");
    assert_eq!(pretty_formula(r"v_1 + v_{12}"), "v₁ + v₁₂");
    assert_eq!(pretty_formula(r"\alpha + \omega"), "α + ω");
    assert_eq!(pretty_formula(r"\Delta x"), "Δ x");
    assert_eq!(pretty_formula(r"\int_0^1 x \, dx"), "∫₀¹ x dx");
    assert_eq!(pretty_formula(r"\sum_{i=1}^{n} i"), "∑_(i=1)^n i");
    assert_eq!(pretty_formula(r"\sqrt{x}"), "√(x)");
    assert_eq!(pretty_formula(r"\sqrt[3]{x+1}"), "³√(x+1)");
    assert_eq!(pretty_formula(r"a \cdot b \times c"), "a · b × c");
    assert_eq!(
        pretty_formula(r"a \leq b \geq c \neq d \approx e \pm f"),
        "a ≤ b ≥ c ≠ d ≈ e ± f"
    );
    assert_eq!(pretty_formula(r"x \rightarrow \infty"), "x → ∞");
    assert_eq!(pretty_formula(r"$E = mc^2$"), "E = mc²");
    assert_eq!(pretty_formula(r"\left( \frac{1}{2} \right)"), "((1)/(2))");
    assert_eq!(
        pretty_formula(r"\frac{\partial f}{\partial x}"),
        "(∂ f)/(∂ x)"
    );
    assert_eq!(
        pretty_formula(r"x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}"),
        "x = (-b ± √(b² - 4ac))/(2a)"
    );
    assert_eq!(pretty_formula(r"\sin\theta + \text{const}"), "sinθ + const");
    // No glyph for it in the bundled font: brackets instead of a blank box.
    assert_eq!(pretty_formula(r"10^{-19}"), "10^(-19)");
    assert_eq!(pretty_formula(r"e^x"), "e^x");
    assert_eq!(pretty_formula(""), "");
    assert_eq!(pretty_formula(r"x^"), "x^");
    assert_eq!(pretty_formula(r"\frac{a}{"), "(a)/()");
}

#[test]
fn inline_formulas_in_text() {
    assert_eq!(
        pretty_inline(r"Ohm: $U = R \cdot I$, so $R = \frac{U}{I}$."),
        "Ohm: U = R · I, so R = (U)/(I)."
    );
    assert_eq!(pretty_inline(r"Use \(a^2\) here"), "Use a² here");
    assert_eq!(pretty_inline("It costs $5"), "It costs $5");
    assert_eq!(
        pretty_inline("No formula, a_b stays"),
        "No formula, a_b stays"
    );
}

#[test]
fn small_text_helpers() {
    assert_eq!(fmt_elapsed(0), "00:00");
    assert_eq!(fmt_elapsed(754), "12:34");
    assert_eq!(fmt_elapsed(3725), "1:02:05");
    assert_eq!(fmt_minutes(45), "45 min");
    assert_eq!(fmt_minutes(125), "2 h 05 min");
    assert_eq!(edit_entry("ab", "c"), "abc");
    assert_eq!(edit_entry("aň", "back"), "a");
    assert_eq!(edit_entry("", "back"), "");
    assert_eq!(
        edit_entry(&"x".repeat(MAX_ENTRY), "y").chars().count(),
        MAX_ENTRY
    );
    assert_eq!(phys_key("a"), PhysKey::Insert("a".into()));
    assert_eq!(phys_key("ř"), PhysKey::Insert("ř".into()));
    assert_eq!(phys_key("\u{8}"), PhysKey::Back);
    assert_eq!(phys_key("\n"), PhysKey::Enter);
    assert_eq!(phys_key("\u{1b}"), PhysKey::Escape);
    assert_eq!(phys_key("\u{f700}"), PhysKey::Other, "arrow up");
    assert_eq!(phys_key(""), PhysKey::Other);
}

#[test]
fn the_launcher_is_never_empty() {
    let tiles = fallback_tiles();
    assert_eq!(tiles.len(), 20, "ask + search + 18 tools");
    for id in [
        "ask",
        "search",
        "feynman",
        "mistakes",
        "mock",
        "socratic",
        "oral",
        "planner",
        "recap",
        "notebook",
        "diagram",
        "reader",
        "essay",
        "cite",
        "balance",
        "drill",
        "reference",
        "algo",
        "vocab",
        "rsvp",
    ] {
        assert!(tiles.iter().any(|t| t.id == id), "{id}");
    }
}

fn every_block_kind() -> HubScreen {
    let kinds = [
        "text", "heading", "formula", "callout", "exam", "confused", "question", "option",
        "option", "good", "bad", "row",
    ];
    HubScreen {
        open: true,
        tool: "mock".into(),
        title: "Mock Exam".into(),
        subtitle: "Physics".into(),
        blocks: kinds
            .iter()
            .map(|k| match *k {
                "formula" => HubBlock::new(k, r"U = R \cdot I^2"),
                "row" => HubBlock::new(k, "c\t299 792 458 m/s\t$3 \\cdot 10^8$"),
                "text" => HubBlock::new(k, "Energy is $E = mc^2$."),
                _ => HubBlock::new(k, format!("a {k} block")),
            })
            .collect(),
        chips: vec![
            HubChip::new("next", "Next question"),
            HubChip::new("hint", "Give me a hint"),
        ],
        input: true,
        input_hint: "Your answer".into(),
        camera: true,
        busy: false,
        big_text: String::new(),
        progress: 0.4,
        timer_s: 105,
        score: "7 / 10".into(),
        knob: "pick".into(),
    }
}

/// One test body on the shared offscreen window. Called from `ui::tests::ui_events_and_callbacks_wire_correctly`:
/// Slint binds the platform to the thread that installed it, so every window test runs on that one test thread.
pub(crate) fn school_suite_behaves() {
    let fx = fixture::wired();
    carry_steps::power_and_carry(&fx);
    class_steps::school_mode_and_recording(&fx);
    hub_steps::study_hub(&fx);
    ask_steps::ask_and_knob(&fx);
    fx.win.hide().unwrap();
}
