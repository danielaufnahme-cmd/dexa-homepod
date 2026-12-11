//! Unit table and conversions of the quick card (length, mass, temperature, volume, speed, data).

use super::{fmt, Card};
use anyhow::{bail, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dim {
    Length,
    Mass,
    Volume,
    Speed,
    Data,
    Temp,
}

struct Unit {
    names: &'static [&'static str],
    dim: Dim,
    /// To the base unit: metre, kilogram, litre, metre per second, byte. Temperatures use `to_c`/`from_c`.
    factor: f64,
}

const UNITS: &[Unit] = &[
    Unit {
        names: &[
            "mm",
            "millimeter",
            "millimeters",
            "millimetre",
            "millimetres",
        ],
        dim: Dim::Length,
        factor: 0.001,
    },
    Unit {
        names: &[
            "cm",
            "centimeter",
            "centimeters",
            "centimetre",
            "centimetres",
        ],
        dim: Dim::Length,
        factor: 0.01,
    },
    Unit {
        names: &["m", "meter", "meters", "metre", "metres"],
        dim: Dim::Length,
        factor: 1.0,
    },
    Unit {
        names: &["km", "kilometer", "kilometers", "kilometre", "kilometres"],
        dim: Dim::Length,
        factor: 1000.0,
    },
    Unit {
        names: &["in", "inch", "inches", "\""],
        dim: Dim::Length,
        factor: 0.0254,
    },
    Unit {
        names: &["ft", "foot", "feet"],
        dim: Dim::Length,
        factor: 0.3048,
    },
    Unit {
        names: &["yd", "yard", "yards"],
        dim: Dim::Length,
        factor: 0.9144,
    },
    Unit {
        names: &["mi", "mile", "miles"],
        dim: Dim::Length,
        factor: 1609.344,
    },
    Unit {
        names: &["nmi", "nautical mile", "nautical miles"],
        dim: Dim::Length,
        factor: 1852.0,
    },
    Unit {
        names: &["mg", "milligram", "milligrams"],
        dim: Dim::Mass,
        factor: 1e-6,
    },
    Unit {
        names: &["g", "gram", "grams"],
        dim: Dim::Mass,
        factor: 0.001,
    },
    Unit {
        names: &["kg", "kilo", "kilos", "kilogram", "kilograms"],
        dim: Dim::Mass,
        factor: 1.0,
    },
    Unit {
        names: &["t", "tonne", "tonnes", "metric ton", "metric tons"],
        dim: Dim::Mass,
        factor: 1000.0,
    },
    Unit {
        names: &["oz", "ounce", "ounces"],
        dim: Dim::Mass,
        factor: 0.028349523125,
    },
    Unit {
        names: &["lb", "lbs", "pound", "pounds"],
        dim: Dim::Mass,
        factor: 0.45359237,
    },
    Unit {
        names: &["st", "stone", "stones"],
        dim: Dim::Mass,
        factor: 6.35029318,
    },
    Unit {
        names: &[
            "ml",
            "milliliter",
            "milliliters",
            "millilitre",
            "millilitres",
        ],
        dim: Dim::Volume,
        factor: 0.001,
    },
    Unit {
        names: &["cl", "centiliter", "centiliters"],
        dim: Dim::Volume,
        factor: 0.01,
    },
    Unit {
        names: &["l", "liter", "liters", "litre", "litres"],
        dim: Dim::Volume,
        factor: 1.0,
    },
    Unit {
        names: &["m3", "cubic meter", "cubic meters"],
        dim: Dim::Volume,
        factor: 1000.0,
    },
    Unit {
        names: &["tsp", "teaspoon", "teaspoons"],
        dim: Dim::Volume,
        factor: 0.00492892159375,
    },
    Unit {
        names: &["tbsp", "tablespoon", "tablespoons"],
        dim: Dim::Volume,
        factor: 0.01478676478125,
    },
    Unit {
        names: &["floz", "fl oz", "fluid ounce", "fluid ounces"],
        dim: Dim::Volume,
        factor: 0.0295735295625,
    },
    Unit {
        names: &["cup", "cups"],
        dim: Dim::Volume,
        factor: 0.2365882365,
    },
    Unit {
        names: &["pt", "pint", "pints"],
        dim: Dim::Volume,
        factor: 0.473176473,
    },
    Unit {
        names: &["qt", "quart", "quarts"],
        dim: Dim::Volume,
        factor: 0.946352946,
    },
    Unit {
        names: &["gal", "gallon", "gallons"],
        dim: Dim::Volume,
        factor: 3.785411784,
    },
    Unit {
        names: &["m/s", "mps", "meters per second"],
        dim: Dim::Speed,
        factor: 1.0,
    },
    Unit {
        names: &[
            "km/h",
            "kph",
            "kmh",
            "kmph",
            "kilometers per hour",
            "kilometres per hour",
        ],
        dim: Dim::Speed,
        factor: 1.0 / 3.6,
    },
    Unit {
        names: &["mph", "mi/h", "miles per hour"],
        dim: Dim::Speed,
        factor: 0.44704,
    },
    Unit {
        names: &["kn", "kt", "knot", "knots"],
        dim: Dim::Speed,
        factor: 0.514444444,
    },
    Unit {
        names: &["ft/s", "fps", "feet per second"],
        dim: Dim::Speed,
        factor: 0.3048,
    },
    Unit {
        names: &["b", "byte", "bytes"],
        dim: Dim::Data,
        factor: 1.0,
    },
    Unit {
        names: &["bit", "bits"],
        dim: Dim::Data,
        factor: 0.125,
    },
    Unit {
        names: &["kb", "kilobyte", "kilobytes"],
        dim: Dim::Data,
        factor: 1e3,
    },
    Unit {
        names: &["mb", "megabyte", "megabytes"],
        dim: Dim::Data,
        factor: 1e6,
    },
    Unit {
        names: &["gb", "gigabyte", "gigabytes"],
        dim: Dim::Data,
        factor: 1e9,
    },
    Unit {
        names: &["tb", "terabyte", "terabytes"],
        dim: Dim::Data,
        factor: 1e12,
    },
    Unit {
        names: &["kib", "kibibyte", "kibibytes"],
        dim: Dim::Data,
        factor: 1024.0,
    },
    Unit {
        names: &["mib", "mebibyte", "mebibytes"],
        dim: Dim::Data,
        factor: 1_048_576.0,
    },
    Unit {
        names: &["gib", "gibibyte", "gibibytes"],
        dim: Dim::Data,
        factor: 1_073_741_824.0,
    },
    Unit {
        names: &["tib", "tebibyte", "tebibytes"],
        dim: Dim::Data,
        factor: 1_099_511_627_776.0,
    },
    Unit {
        names: &[
            "c",
            "celsius",
            "centigrade",
            "°c",
            "degrees celsius",
            "degree celsius",
        ],
        dim: Dim::Temp,
        factor: 0.0,
    },
    Unit {
        names: &[
            "f",
            "fahrenheit",
            "°f",
            "degrees fahrenheit",
            "degree fahrenheit",
        ],
        dim: Dim::Temp,
        factor: 1.0,
    },
    Unit {
        names: &["kelvin", "k", "°k"],
        dim: Dim::Temp,
        factor: 2.0,
    },
];

fn unit(name: &str) -> Option<&'static Unit> {
    let n = name
        .trim()
        .trim_end_matches('.')
        .trim_start_matches("degrees ")
        .trim_start_matches("degree ")
        .trim();
    let n = if n.is_empty() { name.trim() } else { n };
    UNITS
        .iter()
        .find(|u| u.names.contains(&n))
        .or_else(|| UNITS.iter().find(|u| u.names.contains(&name.trim())))
}

fn temp_to_c(v: f64, kind: f64) -> f64 {
    match kind as i32 {
        0 => v,
        1 => (v - 32.0) * 5.0 / 9.0,
        _ => v - 273.15,
    }
}

fn temp_from_c(c: f64, kind: f64) -> f64 {
    match kind as i32 {
        0 => c,
        1 => c * 9.0 / 5.0 + 32.0,
        _ => c + 273.15,
    }
}

/// `value` of unit `from` expressed in unit `to`.
pub fn convert(value: f64, from: &str, to: &str) -> Result<f64> {
    let (Some(a), Some(b)) = (unit(from), unit(to)) else {
        bail!(
            "I do not know the unit \"{}\"",
            if unit(from).is_none() { from } else { to }
        )
    };
    if a.dim != b.dim {
        bail!(
            "{} and {} cannot be converted into each other",
            from.trim(),
            to.trim()
        );
    }
    Ok(if a.dim == Dim::Temp {
        temp_from_c(temp_to_c(value, a.factor), b.factor)
    } else {
        value * a.factor / b.factor
    })
}

pub(super) fn try_units(q: &str) -> Option<Result<Card>> {
    let (left, right) = [" to ", " into ", " in ", " as "].iter().find_map(|sep| {
        q.rfind(sep)
            .map(|i| (q[..i].to_owned(), q[i + sep.len()..].to_owned()))
    })?;
    let num_end =
        left.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '+')))?;
    let num_text = left[..num_end].replace(
        ',',
        if left[..num_end].matches(',').count() == 1
            && !left[..num_end].contains('.')
            && left[..num_end]
                .split(',')
                .nth(1)
                .is_some_and(|d| d.len() != 3)
        {
            "."
        } else {
            ""
        },
    );
    let value: f64 = num_text.parse().ok()?;
    let from = left[num_end..].trim();
    let to = right.trim();
    // only words we know as units start a conversion: otherwise "5 in 10" etc. fall through to the calculator
    unit(from)?;
    unit(to)?;
    Some(convert(value, from, to).map(|r| {
        let title = "Conversion".to_owned();
        let f = unit(from).unwrap();
        let line = format!("{} {} = {} {}", fmt(value), from.trim(), fmt(r), to);
        let back = if f.dim == Dim::Temp {
            None
        } else {
            Some(format!(
                "1 {} = {} {}",
                to,
                fmt(convert(1.0, to, from).unwrap_or(0.0)),
                from.trim()
            ))
        };
        Card {
            title,
            lines: std::iter::once(line).chain(back).collect(),
        }
    }))
}
