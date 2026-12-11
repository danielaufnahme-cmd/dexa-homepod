//! Scaling and metric/imperial conversion of a whole recipe (servings label, ingredients, steps).

use super::quantity::{
    format_qty, is_cooking_unit, is_range_sep, is_skip_unit, next_unit_token, parse_quantity_at,
};
use crate::bus::Recipe;

pub fn scale_recipe(recipe: &mut Recipe, factor: f32) {
    for ing in &mut recipe.ingredients {
        *ing = scale_quantities_in_text(ing, factor, false);
    }
    for st in &mut recipe.steps {
        st.text = scale_quantities_in_text(&st.text, factor, true);
    }
    recipe.servings = scale_servings_label(&recipe.servings, factor);
}

fn scale_servings_label(servings: &str, factor: f32) -> String {
    let trimmed = servings.trim();
    if trimmed.is_empty() {
        return format!("{}x", format_qty(factor as f64, false));
    }
    let scaled = scale_quantities_in_text(trimmed, factor, false);
    if scaled != trimmed {
        if let Some((num_str, rest)) = scaled.split_once(' ') {
            if let Ok(n) = num_str.parse::<f64>() {
                if rest.eq_ignore_ascii_case("serving") && (n - 1.0).abs() > 1e-6 {
                    return format!("{num_str} servings");
                }
                if rest.eq_ignore_ascii_case("servings") && (n - 1.0).abs() <= 1e-6 {
                    return format!("{num_str} serving");
                }
            }
        }
        scaled
    } else {
        format!("{trimmed} ({}x)", format_qty(factor as f64, false))
    }
}

pub fn convert_recipe_units(recipe: &mut Recipe, to_imperial: bool) {
    for ing in &mut recipe.ingredients {
        *ing = convert_units_in_text(ing, to_imperial);
    }
    for st in &mut recipe.steps {
        st.text = convert_units_in_text(&st.text, to_imperial);
    }
}

pub(super) fn detect_prefers_imperial_target(recipe: &Recipe) -> bool {
    let mut metric_hits = 0usize;
    let mut imperial_hits = 0usize;
    let all_text = recipe
        .ingredients
        .iter()
        .chain(recipe.steps.iter().map(|s| &s.text))
        .cloned()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    for marker in ["°c", " c ", "grams", "gram", " ml", "ml ", "kg"] {
        if all_text.contains(marker) {
            metric_hits += 1;
        }
    }
    for marker in ["°f", " f ", "oz", "ounce", "cup", "cups"] {
        if all_text.contains(marker) {
            imperial_hits += 1;
        }
    }
    metric_hits >= imperial_hits
}

pub fn scale_quantities_in_text(text: &str, factor: f32, is_step: bool) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut i = 0usize;
    let factor64 = factor as f64;

    while i < text.len() {
        let prev_char = text[..i].chars().next_back();
        let boundary_ok = match prev_char {
            None => true,
            Some(c) => !c.is_ascii_alphanumeric() && c != '.' && c != '/' && c != '#',
        };

        if boundary_ok {
            if let Some((q1, len1, frac1)) = parse_quantity_at(&text[i..]) {
                let after1 = i + len1;
                // Check for range `q1 - q2` or `q1 to q2`
                let range_match = is_range_sep(&text[after1..]).and_then(|sep_len| {
                    parse_quantity_at(&text[after1 + sep_len..])
                        .map(|(q2, len2, frac2)| (sep_len, q2, len2, frac2))
                });

                let (end_pos, is_range) = match range_match {
                    Some((sep_len, _, len2, _)) => (after1 + sep_len + len2, true),
                    None => (after1, false),
                };

                let (unit_raw, _) = next_unit_token(&text[end_pos..]);
                let unit_lower = unit_raw.to_ascii_lowercase();
                let preceded_by_step = text[..i].to_ascii_lowercase().ends_with("step ");

                let should_scale = if is_skip_unit(&unit_lower) || preceded_by_step {
                    false
                } else if is_step {
                    is_cooking_unit(&unit_lower) || frac1
                } else {
                    true
                };

                if should_scale {
                    let metric_unit = matches!(
                        unit_lower.as_str(),
                        "g" | "gram" | "grams" | "kg" | "mg" | "ml" | "l"
                    );
                    if is_range {
                        let (sep_len, q2, _, frac2) = range_match.unwrap();
                        let s1 = format_qty(q1 * factor64, (frac1 || frac2) && !metric_unit);
                        let s2 = format_qty(q2 * factor64, (frac1 || frac2) && !metric_unit);
                        out.push_str(&s1);
                        out.push_str(&text[after1..after1 + sep_len]);
                        out.push_str(&s2);
                    } else {
                        out.push_str(&format_qty(q1 * factor64, frac1 && !metric_unit));
                    }
                    i = end_pos;
                    continue;
                }
            }
        }

        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub fn convert_units_in_text(text: &str, to_imperial: bool) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut i = 0usize;

    while i < text.len() {
        let prev_char = text[..i].chars().next_back();
        let boundary_ok = match prev_char {
            None => true,
            Some(c) => !c.is_ascii_alphanumeric() && c != '.' && c != '/',
        };

        if boundary_ok {
            if let Some((val, num_len, _)) = parse_quantity_at(&text[i..]) {
                let after_num = &text[i + num_len..];
                let ws_len = after_num.len() - after_num.trim_start().len();
                let unit_slice = &after_num[ws_len..];
                if let Some((replacement, unit_bytes)) =
                    match_and_convert_unit(val, unit_slice, to_imperial)
                {
                    out.push_str(&replacement);
                    i += num_len + ws_len + unit_bytes;
                    continue;
                }
            }
        }

        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn match_and_convert_unit(
    val: f64,
    unit_slice: &str,
    to_imperial: bool,
) -> Option<(String, usize)> {
    // Handle `°C` / `°F` (and `° C` / `° F`)
    if unit_slice.starts_with('°') {
        let deg_len = '°'.len_utf8();
        let after_deg = &unit_slice[deg_len..];
        let inner_ws = after_deg.len() - after_deg.trim_start().len();
        let ch = after_deg[inner_ws..].chars().next()?;
        let next_after = after_deg[inner_ws + ch.len_utf8()..].chars().next();
        if next_after.is_some_and(|c| c.is_ascii_alphabetic()) {
            return None;
        }
        if to_imperial && (ch == 'c' || ch == 'C') {
            let f = (val * 9.0 / 5.0 + 32.0).round() as i64;
            return Some((format!("{f}°F"), deg_len + inner_ws + ch.len_utf8()));
        }
        if !to_imperial && (ch == 'f' || ch == 'F') {
            let c = ((val - 32.0) * 5.0 / 9.0).round() as i64;
            return Some((format!("{c}°C"), deg_len + inner_ws + ch.len_utf8()));
        }
        return None;
    }

    let word_len = unit_slice
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(unit_slice.len());
    if word_len == 0 {
        return None;
    }
    let word = &unit_slice[..word_len];
    let lower = word.to_ascii_lowercase();

    if to_imperial {
        match lower.as_str() {
            "g" | "gram" | "grams" => {
                let oz = val / 28.3495;
                let s = format_decimal_1(oz);
                Some((format!("{s} oz"), word_len))
            }
            "ml" | "milliliter" | "milliliters" => {
                let cups = val / 240.0;
                let label = if (cups - 1.0).abs() < 0.03 {
                    "cup"
                } else {
                    "cups"
                };
                Some((format!("{} {label}", format_qty(cups, true)), word_len))
            }
            _ => None,
        }
    } else {
        match lower.as_str() {
            "oz" | "ounce" | "ounces" => {
                let g = (val * 28.3495).round() as i64;
                Some((format!("{g} g"), word_len))
            }
            "cup" | "cups" => {
                let ml = (val * 240.0).round() as i64;
                Some((format!("{ml} ml"), word_len))
            }
            _ => None,
        }
    }
}

fn format_decimal_1(v: f64) -> String {
    let r = (v * 10.0).round() / 10.0;
    if (r - r.round()).abs() < 1e-4 {
        format!("{}", r.round() as i64)
    } else {
        format!("{r:.1}")
    }
}
