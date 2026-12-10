//! Instant calculator, unit and time-zone card. Pure text in, card out: no `eval`, no shell, no network.
//!
//! * arithmetic with precedence, parentheses, `^`, `sqrt()`, and percentages ("15% of 80", "80 + 15%", "200 - 10%")
//! * conversions for length, mass, temperature, volume, speed and data ("5 miles to km", "72 f in c", "2 gb to mb")
//! * time zones between named cities and zones ("time in Tokyo", "3pm in New York to Madrid"). There is no
//!   tz database in the build; a table of common zones carries the EU, US, Australian and New Zealand daylight
//!   saving rules. Limitation: other places with unusual rules (Egypt, Iran, Israel, Chile, ...) are not included.
//!
//! Output is a [`Card`] (`title` plus `lines`), shown as `Event::QuickCard` and read out by the `quick_calc` tool.

use anyhow::{bail, Result};
use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, TimeZone, Utc, Weekday};

#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub title: String,
    pub lines: Vec<String>,
}

/// Answer one question. `now` is only used by the time-zone part.
pub fn evaluate(input: &str, now: DateTime<Utc>) -> Result<Card> {
    let text = input.trim();
    if text.is_empty() || text.chars().count() > 200 {
        bail!("Ask me something short like \"15% of 80\", \"5 miles to km\" or \"time in Tokyo\"");
    }
    let q = normalize(text);
    if let Some(r) = try_time(&q, now) {
        return r;
    }
    if let Some(r) = try_units(&q) {
        return r;
    }
    let v = calc(&q).map_err(|e| anyhow::anyhow!("I could not work that out: {e}"))?;
    Ok(Card {
        title: "Calculation".into(),
        lines: vec![format!("{} = {}", shown(&q), fmt(v))],
    })
}

fn normalize(s: &str) -> String {
    let mut q = s
        .to_lowercase()
        .replace(['?', '!'], "")
        .replace('\u{a0}', " ");
    for p in [
        "what is ",
        "what's ",
        "whats ",
        "how much is ",
        "how many is ",
        "calculate ",
        "compute ",
        "convert ",
        "please ",
        "tell me ",
        "what are ",
    ] {
        if let Some(rest) = q.trim_start().strip_prefix(p) {
            q = rest.to_owned();
        }
    }
    q.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn shown(q: &str) -> String {
    q.trim_end_matches('.').to_owned()
}

/// 7 significant digits, trailing zeros removed.
pub fn fmt(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    let a = v.abs();
    if !(1e-6..1e15).contains(&a) {
        return format!("{v:.6e}");
    }
    let digits = a.log10().floor() as i32 + 1;
    let decimals = (7 - digits).clamp(0, 9) as usize;
    let s = format!("{v:.decimals$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        s
    }
}

// ------------------------------------------------------------------ arithmetic

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Op(char),
    LParen,
    RParen,
    Pct,
    Sqrt,
}

fn tokenize(q: &str) -> Result<Vec<Tok>> {
    let mut s = q.to_owned();
    for (from, to) in [
        (" percent of ", "% * "),
        ("% of ", "% * "),
        (" percent", "%"),
        (" plus ", " + "),
        (" minus ", " - "),
        (" times ", " * "),
        (" multiplied by ", " * "),
        (" divided by ", " / "),
        (" over ", " / "),
        (" to the power of ", " ^ "),
        (" power ", " ^ "),
        ("×", "*"),
        ("÷", "/"),
        ("squared", "^2"),
        ("cubed", "^3"),
        ("square root of ", "sqrt "),
    ] {
        s = s.replace(from, to);
    }
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            ' ' => i += 1,
            '0'..='9' | '.' => {
                let st = i;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                    i += 1;
                }
                // "1,5" decimal comma, "1,000" thousands: a comma between digits
                let mut text: String = chars[st..i].iter().collect();
                while i + 1 < chars.len() && chars[i] == ',' && chars[i + 1].is_ascii_digit() {
                    let st2 = i + 1;
                    i += 1;
                    while i < chars.len() && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                    let part: String = chars[st2..i].iter().collect();
                    if part.len() == 3 && !text.contains('.') {
                        text.push_str(&part)
                    } else {
                        text.push('.');
                        text.push_str(&part)
                    }
                }
                out.push(Tok::Num(
                    text.parse()
                        .map_err(|_| anyhow::anyhow!("bad number {text}"))?,
                ));
            }
            '+' | '-' | '*' | '/' | '^' => {
                out.push(Tok::Op(c));
                i += 1;
            }
            'x' if out
                .last()
                .is_some_and(|t| matches!(t, Tok::Num(_) | Tok::RParen | Tok::Pct)) =>
            {
                out.push(Tok::Op('*'));
                i += 1;
            }
            '(' => {
                out.push(Tok::LParen);
                i += 1;
            }
            ')' => {
                out.push(Tok::RParen);
                i += 1;
            }
            '%' => {
                out.push(Tok::Pct);
                i += 1;
            }
            's' if chars[i..].iter().collect::<String>().starts_with("sqrt") => {
                out.push(Tok::Sqrt);
                i += 4;
            }
            _ => bail!("I do not understand \"{c}\""),
        }
        if out.len() > 100 {
            bail!("that is too long");
        }
    }
    Ok(out)
}

struct P {
    t: Vec<Tok>,
    i: usize,
    depth: u32,
}

#[derive(Clone, Copy)]
struct Val {
    v: f64,
    pct: bool,
}

impl P {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn expr(&mut self) -> Result<Val> {
        let mut l = self.term()?;
        while let Some(Tok::Op(op @ ('+' | '-'))) = self.peek().cloned() {
            self.i += 1;
            let r = self.term()?;
            // "80 + 15%" = 80 + 15% of 80
            let rv = if r.pct { l.v * r.v } else { r.v };
            l = Val {
                v: if op == '+' { l.v + rv } else { l.v - rv },
                pct: false,
            };
        }
        Ok(l)
    }
    fn term(&mut self) -> Result<Val> {
        let mut l = self.power()?;
        while let Some(Tok::Op(op @ ('*' | '/'))) = self.peek().cloned() {
            self.i += 1;
            let r = self.power()?;
            if op == '/' && r.v == 0.0 {
                bail!("dividing by zero");
            }
            l = Val {
                v: if op == '*' { l.v * r.v } else { l.v / r.v },
                pct: false,
            };
        }
        Ok(l)
    }
    fn power(&mut self) -> Result<Val> {
        let base = self.unary()?;
        if let Some(Tok::Op('^')) = self.peek() {
            self.i += 1;
            let exp = self.power()?;
            let v = base.v.powf(exp.v);
            anyhow::ensure!(v.is_finite(), "that number is too big");
            return Ok(Val { v, pct: false });
        }
        Ok(base)
    }
    fn unary(&mut self) -> Result<Val> {
        match self.peek() {
            Some(Tok::Op('-')) => {
                self.i += 1;
                let v = self.unary()?;
                Ok(Val {
                    v: -v.v,
                    pct: v.pct,
                })
            }
            Some(Tok::Op('+')) => {
                self.i += 1;
                self.unary()
            }
            _ => self.postfix(),
        }
    }
    fn postfix(&mut self) -> Result<Val> {
        let p = self.primary()?;
        if let Some(Tok::Pct) = self.peek() {
            self.i += 1;
            return Ok(Val {
                v: p.v / 100.0,
                pct: true,
            });
        }
        Ok(p)
    }
    fn primary(&mut self) -> Result<Val> {
        self.depth += 1;
        anyhow::ensure!(self.depth < 40, "too many brackets");
        let r = match self.t.get(self.i).cloned() {
            Some(Tok::Num(n)) => {
                self.i += 1;
                Ok(Val { v: n, pct: false })
            }
            Some(Tok::LParen) => {
                self.i += 1;
                let v = self.expr()?;
                anyhow::ensure!(
                    matches!(self.peek(), Some(Tok::RParen)),
                    "a bracket is not closed"
                );
                self.i += 1;
                Ok(Val { v: v.v, pct: false })
            }
            Some(Tok::Sqrt) => {
                self.i += 1;
                let v = self.unary()?;
                anyhow::ensure!(v.v >= 0.0, "the square root of a negative number");
                Ok(Val {
                    v: v.v.sqrt(),
                    pct: false,
                })
            }
            _ => bail!("something is missing"),
        };
        self.depth -= 1;
        r
    }
}

/// Evaluate an arithmetic expression.
pub fn calc(q: &str) -> Result<f64> {
    let t = tokenize(q.trim().trim_end_matches('='))?;
    anyhow::ensure!(!t.is_empty(), "there is nothing to calculate");
    let mut p = P { t, i: 0, depth: 0 };
    let v = p.expr()?;
    anyhow::ensure!(p.i == p.t.len(), "I could not read all of it");
    anyhow::ensure!(v.v.is_finite(), "that number is too big");
    Ok(v.v)
}

// ------------------------------------------------------------------ units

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

fn try_units(q: &str) -> Option<Result<Card>> {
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

// ------------------------------------------------------------------ time zones

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dst {
    None,
    Eu,
    Us,
    Au,
    Nz,
}

struct Zone {
    names: &'static [&'static str],
    display: &'static str,
    std_min: i32,
    dst: Dst,
}

const fn z(names: &'static [&'static str], display: &'static str, std_min: i32, dst: Dst) -> Zone {
    Zone {
        names,
        display,
        std_min,
        dst,
    }
}

const ZONES: &[Zone] = &[
    z(&["utc", "gmt", "zulu"], "UTC", 0, Dst::None),
    z(
        &[
            "london",
            "uk",
            "britain",
            "england",
            "bst",
            "edinburgh",
            "glasgow",
        ],
        "London",
        0,
        Dst::Eu,
    ),
    z(&["dublin", "ireland"], "Dublin", 0, Dst::Eu),
    z(&["lisbon", "portugal"], "Lisbon", 0, Dst::Eu),
    z(
        &[
            "madrid",
            "barcelona",
            "spain",
            "valencia",
            "seville",
            "malaga",
            "málaga",
            "bilbao",
        ],
        "Madrid",
        60,
        Dst::Eu,
    ),
    z(&["paris", "france"], "Paris", 60, Dst::Eu),
    z(
        &[
            "berlin",
            "germany",
            "munich",
            "hamburg",
            "frankfurt",
            "cet",
            "cest",
        ],
        "Berlin",
        60,
        Dst::Eu,
    ),
    z(&["rome", "italy", "milan"], "Rome", 60, Dst::Eu),
    z(&["amsterdam", "netherlands"], "Amsterdam", 60, Dst::Eu),
    z(&["brussels", "belgium"], "Brussels", 60, Dst::Eu),
    z(&["vienna", "austria"], "Vienna", 60, Dst::Eu),
    z(
        &["prague", "czechia", "czech republic", "praha", "brno"],
        "Prague",
        60,
        Dst::Eu,
    ),
    z(&["warsaw", "poland"], "Warsaw", 60, Dst::Eu),
    z(
        &["zurich", "zürich", "switzerland", "geneva"],
        "Zurich",
        60,
        Dst::Eu,
    ),
    z(&["stockholm", "sweden"], "Stockholm", 60, Dst::Eu),
    z(&["oslo", "norway"], "Oslo", 60, Dst::Eu),
    z(&["copenhagen", "denmark"], "Copenhagen", 60, Dst::Eu),
    z(&["budapest", "hungary"], "Budapest", 60, Dst::Eu),
    z(&["athens", "greece", "eet", "eest"], "Athens", 120, Dst::Eu),
    z(&["helsinki", "finland"], "Helsinki", 120, Dst::Eu),
    z(&["kyiv", "kiev", "ukraine"], "Kyiv", 120, Dst::Eu),
    z(&["bucharest", "romania"], "Bucharest", 120, Dst::Eu),
    z(
        &["istanbul", "turkey", "ankara"],
        "Istanbul",
        180,
        Dst::None,
    ),
    z(&["moscow", "russia"], "Moscow", 180, Dst::None),
    z(&["nairobi", "kenya"], "Nairobi", 180, Dst::None),
    z(
        &["johannesburg", "south africa", "cape town"],
        "Johannesburg",
        120,
        Dst::None,
    ),
    z(&["lagos", "nigeria"], "Lagos", 60, Dst::None),
    z(&["dubai", "abu dhabi", "uae"], "Dubai", 240, Dst::None),
    z(&["karachi", "pakistan"], "Karachi", 300, Dst::None),
    z(
        &[
            "delhi",
            "new delhi",
            "mumbai",
            "india",
            "bangalore",
            "kolkata",
            "ist",
        ],
        "Delhi",
        330,
        Dst::None,
    ),
    z(&["dhaka", "bangladesh"], "Dhaka", 360, Dst::None),
    z(
        &["bangkok", "thailand", "jakarta", "hanoi", "vietnam"],
        "Bangkok",
        420,
        Dst::None,
    ),
    z(
        &[
            "singapore",
            "hong kong",
            "beijing",
            "shanghai",
            "china",
            "manila",
            "taipei",
            "kuala lumpur",
            "perth",
        ],
        "Singapore",
        480,
        Dst::None,
    ),
    z(
        &["tokyo", "japan", "osaka", "seoul", "korea", "jst"],
        "Tokyo",
        540,
        Dst::None,
    ),
    z(
        &["sydney", "melbourne", "canberra", "australia"],
        "Sydney",
        600,
        Dst::Au,
    ),
    z(&["brisbane"], "Brisbane", 600, Dst::None),
    z(
        &["auckland", "new zealand", "wellington"],
        "Auckland",
        720,
        Dst::Nz,
    ),
    z(
        &[
            "new york",
            "nyc",
            "washington",
            "boston",
            "miami",
            "atlanta",
            "toronto",
            "montreal",
            "est",
            "edt",
            "eastern",
        ],
        "New York",
        -300,
        Dst::Us,
    ),
    z(
        &[
            "chicago", "dallas", "houston", "austin", "cst", "cdt", "central",
        ],
        "Chicago",
        -360,
        Dst::Us,
    ),
    z(&["mexico city", "mexico"], "Mexico City", -360, Dst::None),
    z(
        &["denver", "salt lake city", "mst", "mdt", "mountain"],
        "Denver",
        -420,
        Dst::Us,
    ),
    z(&["phoenix", "arizona"], "Phoenix", -420, Dst::None),
    z(
        &[
            "los angeles",
            "san francisco",
            "seattle",
            "vancouver",
            "california",
            "san diego",
            "las vegas",
            "portland",
            "pst",
            "pdt",
            "pacific",
            "la",
        ],
        "Los Angeles",
        -480,
        Dst::Us,
    ),
    z(&["anchorage", "alaska"], "Anchorage", -540, Dst::Us),
    z(&["honolulu", "hawaii"], "Honolulu", -600, Dst::None),
    z(
        &[
            "sao paulo",
            "são paulo",
            "rio",
            "rio de janeiro",
            "brazil",
            "brasilia",
        ],
        "São Paulo",
        -180,
        Dst::None,
    ),
    z(
        &["buenos aires", "argentina"],
        "Buenos Aires",
        -180,
        Dst::None,
    ),
    z(
        &["bogota", "bogotá", "colombia", "lima", "peru"],
        "Bogotá",
        -300,
        Dst::None,
    ),
];

fn zone(name: &str) -> Option<&'static Zone> {
    let n = name.trim().trim_start_matches("the ").trim();
    ZONES.iter().find(|z| z.names.contains(&n))
}

fn nth_weekday(year: i32, month: u32, wd: Weekday, n: u32) -> NaiveDate {
    let first = NaiveDate::from_ymd_opt(year, month, 1).unwrap();
    let shift =
        (7 + wd.num_days_from_monday() as i64 - first.weekday().num_days_from_monday() as i64) % 7;
    first + Duration::days(shift + 7 * (n as i64 - 1))
}

fn last_weekday(year: i32, month: u32, wd: Weekday) -> NaiveDate {
    let next_first = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    }
    .unwrap();
    let last = next_first - Duration::days(1);
    last - Duration::days(
        (7 + last.weekday().num_days_from_monday() as i64 - wd.num_days_from_monday() as i64) % 7,
    )
}

fn at_utc(d: NaiveDate, h: u32, local_offset_min: i32) -> DateTime<Utc> {
    Utc.from_utc_datetime(&d.and_time(NaiveTime::from_hms_opt(h, 0, 0).unwrap()))
        - Duration::minutes(local_offset_min as i64)
}

/// Offset from UTC in minutes of `zone` at the moment `utc`.
pub fn offset_minutes(zone_std_min: i32, rule: Dst, utc: DateTime<Utc>) -> i32 {
    let y = utc.year();
    let dst = match rule {
        Dst::None => false,
        // last Sunday of March 01:00 UTC to last Sunday of October 01:00 UTC
        Dst::Eu => {
            utc >= at_utc(last_weekday(y, 3, Weekday::Sun), 1, 0)
                && utc < at_utc(last_weekday(y, 10, Weekday::Sun), 1, 0)
        }
        // second Sunday of March 02:00 local standard to first Sunday of November 02:00 local daylight
        Dst::Us => {
            utc >= at_utc(nth_weekday(y, 3, Weekday::Sun, 2), 2, zone_std_min)
                && utc < at_utc(nth_weekday(y, 11, Weekday::Sun, 1), 2, zone_std_min + 60)
        }
        // southern hemisphere: DST from first Sunday of October 02:00 standard until first Sunday of April 03:00 daylight
        Dst::Au => {
            utc >= at_utc(nth_weekday(y, 10, Weekday::Sun, 1), 2, zone_std_min)
                || utc < at_utc(nth_weekday(y, 4, Weekday::Sun, 1), 3, zone_std_min + 60)
        }
        // from the last Sunday of September 02:00 standard until the first Sunday of April 03:00 daylight
        Dst::Nz => {
            utc >= at_utc(last_weekday(y, 9, Weekday::Sun), 2, zone_std_min)
                || utc < at_utc(nth_weekday(y, 4, Weekday::Sun, 1), 3, zone_std_min + 60)
        }
    };
    zone_std_min + if dst { 60 } else { 0 }
}

fn zone_offset(z: &Zone, utc: DateTime<Utc>) -> i32 {
    offset_minutes(z.std_min, z.dst, utc)
}

fn local_in(z: &Zone, utc: DateTime<Utc>) -> chrono::NaiveDateTime {
    (utc + Duration::minutes(zone_offset(z, utc) as i64)).naive_utc()
}

/// The UTC instant when the wall clock of `z` shows `local`.
fn to_utc(z: &Zone, local: chrono::NaiveDateTime) -> DateTime<Utc> {
    let guess = Utc.from_utc_datetime(&local) - Duration::minutes(z.std_min as i64);
    Utc.from_utc_datetime(&local) - Duration::minutes(zone_offset(z, guess) as i64)
}

fn utc_label(z: &Zone, utc: DateTime<Utc>) -> String {
    let o = zone_offset(z, utc);
    format!(
        "UTC{}{:02}:{:02}",
        if o < 0 { '-' } else { '+' },
        o.abs() / 60,
        o.abs() % 60
    )
}

/// "3pm", "3:30 pm", "15:30", "noon", "midnight" at the start of `s`: (hour, minute, rest).
fn parse_clock(s: &str) -> Option<(u32, u32, &str)> {
    let s = s.trim_start();
    for (w, h) in [("noon", 12), ("midnight", 0)] {
        if let Some(r) = s.strip_prefix(w) {
            return Some((h, 0, r));
        }
    }
    let d1 = s.find(|c: char| !c.is_ascii_digit())?;
    if d1 == 0 || d1 > 2 {
        return None;
    }
    let mut h: u32 = s[..d1].parse().ok()?;
    let mut rest = &s[d1..];
    let mut m = 0;
    if let Some(r) = rest.strip_prefix(':') {
        let d2 = r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len());
        if d2 != 2 {
            return None;
        }
        m = r[..2].parse().ok()?;
        rest = &r[2..];
    }
    let r2 = rest.trim_start();
    let (ampm, rest) = if let Some(r) = r2.strip_prefix("am").or_else(|| r2.strip_prefix("a.m.")) {
        (Some(false), r)
    } else if let Some(r) = r2.strip_prefix("pm").or_else(|| r2.strip_prefix("p.m.")) {
        (Some(true), r)
    } else {
        (None, rest)
    };
    match ampm {
        Some(pm) => {
            if !(1..=12).contains(&h) {
                return None;
            }
            h = (h % 12) + if pm { 12 } else { 0 };
        }
        None if d1 <= 2 && !s[d1..].starts_with(':') => return None, // a bare number is not a time
        None => {}
    }
    (h < 24 && m < 60).then_some((h, m, rest))
}

fn try_time(q: &str, now: DateTime<Utc>) -> Option<Result<Card>> {
    // "time in tokyo", "what time is it in tokyo", "current time in new york"
    if !q.chars().any(|c| c.is_ascii_digit()) && q.contains("time") {
        let name = q
            .rfind(" in ")
            .map(|i| &q[i + 4..])
            .or_else(|| q.strip_prefix("time ").map(|r| r.trim_start_matches("in ")))?;
        let name = name
            .trim()
            .trim_end_matches(" now")
            .trim_end_matches(" right now");
        let zn = zone(name)?;
        let local = local_in(zn, now);
        return Some(Ok(Card {
            title: format!("Time in {}", zn.display),
            lines: vec![
                local.format("%H:%M, %A %-d %B").to_string(),
                utc_label(zn, now),
            ],
        }));
    }
    // "3pm in new york to madrid", "15:30 london in tokyo", "10 am berlin to tokyo"
    let (h, m, rest) = parse_clock(q)?;
    let rest = rest
        .trim()
        .trim_start_matches("in ")
        .trim_start_matches("at ")
        .trim_start_matches("from ")
        .trim();
    let (a, b) = [" to ", " in ", " into "]
        .iter()
        .find_map(|sep| rest.find(sep).map(|i| (&rest[..i], &rest[i + sep.len()..])))?;
    let (za, zb) = (zone(a)?, zone(b)?);
    let local_a = local_in(za, now)
        .date()
        .and_time(NaiveTime::from_hms_opt(h, m, 0)?);
    let utc = to_utc(za, local_a);
    let local_b = local_in(zb, utc);
    let day = (local_b.date() - local_a.date()).num_days();
    let note = match day {
        0 => String::new(),
        1 => " (next day)".into(),
        -1 => " (previous day)".into(),
        n => format!(" ({n:+} days)"),
    };
    Some(Ok(Card {
        title: format!("{} to {}", za.display, zb.display),
        lines: vec![
            format!(
                "{:02}:{:02} in {} = {}{} in {}",
                h,
                m,
                za.display,
                local_b.format("%H:%M"),
                note,
                zb.display
            ),
            format!(
                "{} {} / {} {}",
                za.display,
                utc_label(za, utc),
                zb.display,
                utc_label(zb, utc)
            ),
        ],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Timelike;

    fn utc(y: i32, m: u32, d: u32, h: u32, mi: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, d, h, mi, 0).unwrap()
    }
    fn ev(s: &str) -> Card {
        evaluate(s, utc(2026, 12, 9, 12, 0)).unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    #[test]
    fn arithmetic_has_precedence_and_brackets() {
        for (q, want) in [
            ("2 + 3 * 4", 14.0),
            ("(2 + 3) * 4", 20.0),
            ("2 ^ 3 ^ 2", 512.0),
            ("-3 + 5", 2.0),
            ("10 / 4", 2.5),
            ("2 * -3", -6.0),
            ("sqrt(16) + 1", 5.0),
            ("7 x 6", 42.0),
            ("1,5 * 2", 3.0),
            ("1,000 + 1", 1001.0),
            ("12 plus 30 minus 2", 40.0),
            ("9 divided by 3", 3.0),
            ("5 squared", 25.0),
            ("10 - 2 - 3", 5.0),
            ("100 / 5 / 2", 10.0),
        ] {
            assert!((calc(q).unwrap() - want).abs() < 1e-9, "{q}");
        }
        assert_eq!(
            ev("what is 3 * (4 + 5)?").lines,
            vec!["3 * (4 + 5) = 27".to_string()]
        );
        assert!(calc("1 / 0").is_err());
        assert!(calc("2 +").is_err());
        assert!(calc("(2").is_err());
        assert!(calc("2 ) 3").is_err());
        assert!(calc("rm -rf /").is_err());
        assert!(calc("10 ^ 1000").is_err());
        assert!(calc(&"(".repeat(100)).is_err());
        assert!(calc("sqrt(-1)").is_err());
    }

    #[test]
    fn percentages() {
        assert_eq!(calc("15% of 80").unwrap(), 12.0);
        assert_eq!(calc("15 percent of 80").unwrap(), 12.0);
        assert_eq!(calc("80 + 15%").unwrap(), 92.0);
        assert_eq!(calc("200 - 10%").unwrap(), 180.0);
        assert_eq!(calc("50%").unwrap(), 0.5);
        assert_eq!(calc("200 * 10%").unwrap(), 20.0);
    }

    #[test]
    fn unit_conversions() {
        let near = |s: &str, want: f64| {
            let l = ev(s).lines[0].clone();
            let v: f64 = l
                .split(" = ")
                .nth(1)
                .unwrap()
                .split(' ')
                .next()
                .unwrap()
                .parse()
                .unwrap();
            assert!((v - want).abs() / want.abs().max(1.0) < 1e-4, "{s}: {l}");
        };
        near("5 miles to km", 8.04672);
        near("100 km/h to mph", 62.1371);
        near("72 f in c", 22.2222);
        near("0 c to f", 32.0);
        near("0 c to k", 273.15);
        near("-40 f to c", -40.0);
        near("2 gb to mb", 2000.0);
        near("1 gib to mib", 1024.0);
        near("2 liters to gallons", 0.528344);
        near("1 cup to ml", 236.588);
        near("180 lb to kg", 81.6466);
        near("6 feet to cm", 182.88);
        near("10 in in cm", 25.4);
        near("what is 5 kg in pounds", 11.0231);
        assert!(evaluate("5 kg to km", Utc::now()).is_err());
        assert!(evaluate("5 flurbs to km", Utc::now()).is_err());
    }

    #[test]
    fn daylight_saving_rules() {
        // Madrid: +1 in winter, +2 in summer
        assert_eq!(offset_minutes(60, Dst::Eu, utc(2026, 1, 15, 12, 0)), 60);
        assert_eq!(offset_minutes(60, Dst::Eu, utc(2026, 7, 15, 12, 0)), 120);
        // EU switch: last Sunday of March 2026 = 29th, 01:00 UTC
        assert_eq!(offset_minutes(60, Dst::Eu, utc(2026, 3, 29, 0, 59)), 60);
        assert_eq!(offset_minutes(60, Dst::Eu, utc(2026, 3, 29, 1, 0)), 120);
        assert_eq!(offset_minutes(60, Dst::Eu, utc(2026, 10, 25, 0, 59)), 120);
        assert_eq!(offset_minutes(60, Dst::Eu, utc(2026, 10, 25, 1, 0)), 60);
        // New York: second Sunday of March 2026 = 8th, 02:00 EST = 07:00 UTC; first Sunday of November = 1st, 02:00 EDT = 06:00 UTC
        assert_eq!(offset_minutes(-300, Dst::Us, utc(2026, 3, 8, 6, 59)), -300);
        assert_eq!(offset_minutes(-300, Dst::Us, utc(2026, 3, 8, 7, 0)), -240);
        assert_eq!(offset_minutes(-300, Dst::Us, utc(2026, 11, 1, 5, 59)), -240);
        assert_eq!(offset_minutes(-300, Dst::Us, utc(2026, 11, 1, 6, 0)), -300);
        // Sydney (southern): daylight time in January, not in July
        assert_eq!(offset_minutes(600, Dst::Au, utc(2026, 1, 15, 0, 0)), 660);
        assert_eq!(offset_minutes(600, Dst::Au, utc(2026, 7, 15, 0, 0)), 600);
        assert_eq!(offset_minutes(600, Dst::Au, utc(2026, 12, 9, 0, 0)), 660);
        assert_eq!(offset_minutes(720, Dst::Nz, utc(2026, 1, 15, 0, 0)), 780);
        assert_eq!(offset_minutes(720, Dst::Nz, utc(2026, 7, 15, 0, 0)), 720);
        assert_eq!(offset_minutes(540, Dst::None, utc(2026, 7, 15, 0, 0)), 540);
    }

    #[test]
    fn time_zone_questions() {
        let c = ev("what time is it in Tokyo?");
        assert_eq!(c.title, "Time in Tokyo");
        assert!(
            c.lines[0].starts_with("21:00, Wednesday 9 December"),
            "{:?}",
            c.lines
        );
        // 3pm New York (EST in December, UTC-5) = 21:00 Madrid (UTC+1)
        let c = ev("3pm in New York to Madrid");
        assert!(
            c.lines[0].starts_with("15:00 in New York = 21:00 in Madrid"),
            "{:?}",
            c.lines
        );
        let c = ev("10:30 pm london to tokyo");
        assert!(
            c.lines[0].contains("07:30 (next day) in Tokyo"),
            "{:?}",
            c.lines
        );
        let c = ev("9am tokyo to los angeles");
        assert!(
            c.lines[0].contains("16:00 (previous day) in Los Angeles"),
            "{:?}",
            c.lines
        );
        // summer: the same question gives a different answer
        let c = evaluate("3pm new york to madrid", utc(2026, 7, 9, 12, 0)).unwrap();
        assert!(c.lines[0].contains("21:00 in Madrid"), "{:?}", c.lines); // both on summer time: still 6 hours
        let c = evaluate("3pm new york to london", utc(2026, 3, 15, 12, 0)).unwrap(); // US already on DST, UK not yet
        assert!(c.lines[0].contains("19:00 in London"), "{:?}", c.lines);
        assert!(evaluate("time in atlantis", Utc::now()).is_err());
        assert_eq!(parse_clock("3pm rest"), Some((15, 0, " rest")));
        assert_eq!(parse_clock("12 am x"), Some((0, 0, " x")));
        assert_eq!(parse_clock("15:30 x"), Some((15, 30, " x")));
        assert_eq!(parse_clock("12 x"), None);
        assert_eq!(parse_clock("25:00"), None);
        let tokyo = local_in(zone("tokyo").unwrap(), utc(2026, 1, 1, 0, 0));
        assert_eq!((tokyo.hour(), tokyo.minute()), (9, 0));
    }

    #[test]
    fn input_limits_and_formatting() {
        assert!(evaluate("", Utc::now()).is_err());
        assert!(evaluate(&"1+".repeat(200), Utc::now()).is_err());
        assert_eq!(fmt(62.13711922), "62.13712");
        assert_eq!(fmt(1.0 / 3.0), "0.3333333");
        assert_eq!(fmt(12.0), "12");
        assert_eq!(fmt(1_234_567.0), "1234567");
        assert_eq!(fmt(0.0), "0");
        assert_eq!(ev("0.1 + 0.2").lines[0], "0.1 + 0.2 = 0.3");
    }
}
