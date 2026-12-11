//! Voice tool: unit conversion, and the pure conversion table behind it.

use serde_json::{json, Value};

use crate::tools::async_trait_shim::BoxFuture;
use crate::tools::{Tool, ToolCtx};

pub struct ConvertUnitsTool;
impl Tool for ConvertUnitsTool {
    fn spec(&self) -> Value {
        json!({
            "name": "convert_units",
            "description": "Convert cooking and weather units: Celsius/Fahrenheit, grams/ounces/kg/pounds, ml/liters/cups/tbsp/tsp/fl_oz.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "value": { "type": "number", "description": "Numeric value to convert" },
                    "from": { "type": "string", "description": "Source unit (e.g. c, f, g, oz, kg, lb, ml, l, cup, tbsp, tsp, fl_oz)" },
                    "to": { "type": "string", "description": "Target unit" }
                },
                "required": ["value", "from", "to"]
            }
        })
    }

    fn call(&self, _ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let value = input
                .get("value")
                .and_then(Value::as_f64)
                .ok_or_else(|| anyhow::anyhow!("value is required"))?;
            let from = input.get("from").and_then(Value::as_str).unwrap_or("");
            let to = input.get("to").and_then(Value::as_str).unwrap_or("");
            let (out, canonical_to) = convert_unit_value(value, from, to)?;
            Ok(format!("{value} {from} = {out:.2} {canonical_to}"))
        })
    }
}

pub fn convert_unit_value(value: f64, from: &str, to: &str) -> anyhow::Result<(f64, &'static str)> {
    fn norm(u: &str) -> String {
        u.trim()
            .to_ascii_lowercase()
            .trim_start_matches('°')
            .replace([' ', '-'], "_")
    }
    let f = norm(from);
    let t = norm(to);

    // Temperature
    let is_c = |s: &str| matches!(s, "c" | "celsius" | "deg_c");
    let is_f = |s: &str| matches!(s, "f" | "fahrenheit" | "deg_f");
    if is_c(&f) && is_f(&t) {
        return Ok((value * 9.0 / 5.0 + 32.0, "°F"));
    }
    if is_f(&f) && is_c(&t) {
        return Ok(((value - 32.0) * 5.0 / 9.0, "°C"));
    }

    // Weight -> grams
    let to_grams = |s: &str| -> Option<f64> {
        match s {
            "g" | "gram" | "grams" => Some(1.0),
            "kg" | "kilogram" | "kilograms" => Some(1000.0),
            "oz" | "ounce" | "ounces" => Some(28.349523125),
            "lb" | "lbs" | "pound" | "pounds" => Some(453.59237),
            _ => None,
        }
    };
    let weight_label = |s: &str| -> Option<&'static str> {
        match s {
            "g" | "gram" | "grams" => Some("g"),
            "kg" | "kilogram" | "kilograms" => Some("kg"),
            "oz" | "ounce" | "ounces" => Some("oz"),
            "lb" | "lbs" | "pound" | "pounds" => Some("lb"),
            _ => None,
        }
    };
    if let (Some(fg), Some(tg), Some(lbl)) = (to_grams(&f), to_grams(&t), weight_label(&t)) {
        return Ok(((value * fg) / tg, lbl));
    }

    // Volume -> ml
    let to_ml = |s: &str| -> Option<f64> {
        match s {
            "ml" | "milliliter" | "milliliters" | "millilitre" | "millilitres" => Some(1.0),
            "l" | "liter" | "liters" | "litre" | "litres" => Some(1000.0),
            "dl" | "deciliter" | "deciliters" => Some(100.0),
            "cup" | "cups" => Some(240.0),
            "tbsp" | "tablespoon" | "tablespoons" => Some(15.0),
            "tsp" | "teaspoon" | "teaspoons" => Some(5.0),
            "fl_oz" | "floz" | "fluid_ounce" | "fluid_ounces" => Some(29.5735),
            _ => None,
        }
    };
    let vol_label = |s: &str| -> Option<&'static str> {
        match s {
            "ml" | "milliliter" | "milliliters" | "millilitre" | "millilitres" => Some("ml"),
            "l" | "liter" | "liters" | "litre" | "litres" => Some("L"),
            "dl" | "deciliter" | "deciliters" => Some("dl"),
            "cup" | "cups" => Some("cups"),
            "tbsp" | "tablespoon" | "tablespoons" => Some("tbsp"),
            "tsp" | "teaspoon" | "teaspoons" => Some("tsp"),
            "fl_oz" | "floz" | "fluid_ounce" | "fluid_ounces" => Some("fl oz"),
            _ => None,
        }
    };
    if let (Some(fm), Some(tm), Some(lbl)) = (to_ml(&f), to_ml(&t), vol_label(&t)) {
        return Ok(((value * fm) / tm, lbl));
    }

    anyhow::bail!("Cannot convert from '{from}' to '{to}'")
}
