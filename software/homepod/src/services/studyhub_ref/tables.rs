//! Trigonometric identities, derivative and integral tables and the reference sections that list them.

use super::constants::constant_rows;
use super::elements::element_rows;
use crate::services::schooltypes::HubBlock;

pub const TRIG: [&str; 18] = [
    r"\sin^2 x + \cos^2 x = 1",
    r"1 + \tan^2 x = \sec^2 x",
    r"1 + \cot^2 x = \csc^2 x",
    r"\tan x = \frac{\sin x}{\cos x}",
    r"\sin(a \pm b) = \sin a \cos b \pm \cos a \sin b",
    r"\cos(a \pm b) = \cos a \cos b \mp \sin a \sin b",
    r"\tan(a \pm b) = \frac{\tan a \pm \tan b}{1 \mp \tan a \tan b}",
    r"\sin 2x = 2 \sin x \cos x",
    r"\cos 2x = \cos^2 x - \sin^2 x = 2\cos^2 x - 1 = 1 - 2\sin^2 x",
    r"\tan 2x = \frac{2 \tan x}{1 - \tan^2 x}",
    r"\sin^2 x = \frac{1 - \cos 2x}{2}",
    r"\cos^2 x = \frac{1 + \cos 2x}{2}",
    r"\sin a \cos b = \frac{1}{2}[\sin(a+b) + \sin(a-b)]",
    r"\cos a \cos b = \frac{1}{2}[\cos(a+b) + \cos(a-b)]",
    r"\sin a \sin b = \frac{1}{2}[\cos(a-b) - \cos(a+b)]",
    r"\sin(-x) = -\sin x,\quad \cos(-x) = \cos x",
    r"\sin(\tfrac{\pi}{2} - x) = \cos x",
    r"e^{ix} = \cos x + i \sin x",
];

/// (f(x), f'(x))
pub const DERIVATIVES: [(&str, &str); 16] = [
    ("x^n", "n x^{n-1}"),
    ("e^x", "e^x"),
    ("a^x", "a^x \\ln a"),
    ("\\ln x", "1/x"),
    ("\\log_a x", "1/(x \\ln a)"),
    ("\\sin x", "\\cos x"),
    ("\\cos x", "-\\sin x"),
    ("\\tan x", "\\sec^2 x"),
    ("\\arcsin x", "1/\\sqrt{1-x^2}"),
    ("\\arccos x", "-1/\\sqrt{1-x^2}"),
    ("\\arctan x", "1/(1+x^2)"),
    ("\\sinh x", "\\cosh x"),
    ("\\cosh x", "\\sinh x"),
    ("f g", "f' g + f g'   (product rule)"),
    ("f / g", "(f' g - f g') / g^2   (quotient rule)"),
    ("f(g(x))", "f'(g(x)) \\cdot g'(x)   (chain rule)"),
];

/// (f(x), integral of f(x) dx without the constant)
pub const INTEGRALS: [(&str, &str); 16] = [
    ("x^n  (n != -1)", "x^{n+1}/(n+1)"),
    ("1/x", "\\ln|x|"),
    ("e^x", "e^x"),
    ("a^x", "a^x / \\ln a"),
    ("\\sin x", "-\\cos x"),
    ("\\cos x", "\\sin x"),
    ("\\tan x", "-\\ln|\\cos x|"),
    ("\\sec^2 x", "\\tan x"),
    ("1/(1+x^2)", "\\arctan x"),
    ("1/\\sqrt{1-x^2}", "\\arcsin x"),
    ("\\sinh x", "\\cosh x"),
    ("\\cosh x", "\\sinh x"),
    ("\\ln x", "x \\ln x - x"),
    ("1/(a^2+x^2)", "(1/a) \\arctan(x/a)"),
    ("u v'", "u v - \\int u' v   (by parts)"),
    (
        "f(g(x)) g'(x)",
        "\\int f(u) du with u = g(x)   (substitution)",
    ),
];

/// Section ids of the reference sheet, with their labels.
pub const REF_SECTIONS: [(&str, &str); 5] = [
    ("periodic", "Periodic table"),
    ("constants", "Constants"),
    ("trig", "Trig identities"),
    ("derivatives", "Derivatives"),
    ("integrals", "Integrals"),
];

/// The blocks of one reference section (unknown id = the constants).
pub fn reference_blocks(section: &str) -> Vec<HubBlock> {
    match section {
        "periodic" => {
            let mut v = vec![HubBlock::new(
                "heading",
                "Z · Symbol · Name · Mass · Group · Period",
            )];
            v.extend(element_rows(0));
            v
        }
        s if s.starts_with("periodic:") => {
            let p: u8 = s[9..].parse().unwrap_or(0);
            let mut v = vec![HubBlock::new("heading", format!("Period {p}"))];
            v.extend(element_rows(p));
            v
        }
        "trig" => TRIG.iter().map(|t| HubBlock::new("formula", *t)).collect(),
        "derivatives" => DERIVATIVES
            .iter()
            .map(|(f, d)| HubBlock::new("row", format!("{f}\t{d}")))
            .collect(),
        "integrals" => INTEGRALS
            .iter()
            .map(|(f, d)| HubBlock::new("row", format!("{f}\t{d}")))
            .collect(),
        _ => {
            let mut v = vec![HubBlock::new(
                "callout",
                "CODATA 2019. Exact = fixed by the SI definition.",
            )];
            v.extend(constant_rows());
            v
        }
    }
}
