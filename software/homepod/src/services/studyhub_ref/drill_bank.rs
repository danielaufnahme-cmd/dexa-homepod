//! The formula and unit drill question bank.

/// (question, correct answer, three wrong answers)
pub type DrillItem = (&'static str, &'static str, [&'static str; 3]);

pub const DRILL_BANK: [DrillItem; 46] = [
    (
        "SI unit of force",
        "newton (N)",
        ["joule (J)", "pascal (Pa)", "watt (W)"],
    ),
    (
        "SI unit of energy",
        "joule (J)",
        ["newton (N)", "watt (W)", "pascal (Pa)"],
    ),
    (
        "SI unit of power",
        "watt (W)",
        ["joule (J)", "volt (V)", "newton (N)"],
    ),
    (
        "SI unit of pressure",
        "pascal (Pa)",
        ["newton (N)", "joule (J)", "tesla (T)"],
    ),
    (
        "SI unit of electric charge",
        "coulomb (C)",
        ["ampere (A)", "farad (F)", "volt (V)"],
    ),
    (
        "SI unit of capacitance",
        "farad (F)",
        ["henry (H)", "ohm (Ω)", "coulomb (C)"],
    ),
    (
        "SI unit of inductance",
        "henry (H)",
        ["farad (F)", "weber (Wb)", "tesla (T)"],
    ),
    (
        "SI unit of resistance",
        "ohm (Ω)",
        ["siemens (S)", "volt (V)", "henry (H)"],
    ),
    (
        "SI unit of frequency",
        "hertz (Hz)",
        ["becquerel (Bq)", "radian (rad)", "watt (W)"],
    ),
    (
        "SI unit of magnetic flux density",
        "tesla (T)",
        ["weber (Wb)", "henry (H)", "gauss (G)"],
    ),
    (
        "SI unit of amount of substance",
        "mole (mol)",
        ["gram (g)", "candela (cd)", "kelvin (K)"],
    ),
    (
        "SI base unit of luminous intensity",
        "candela (cd)",
        ["lumen (lm)", "lux (lx)", "watt (W)"],
    ),
    (
        "Newton's second law",
        "F = m a",
        ["F = m v", "F = m / a", "F = a / m"],
    ),
    (
        "Kinetic energy",
        "E = ½ m v²",
        ["E = m v²", "E = ½ m v", "E = m g h"],
    ),
    (
        "Gravitational potential energy near Earth",
        "E = m g h",
        ["E = ½ m g h", "E = m g / h", "E = m h²"],
    ),
    (
        "Work done by a constant force along the path",
        "W = F s cos θ",
        ["W = F s sin θ", "W = F / s", "W = F t"],
    ),
    (
        "Power in terms of work",
        "P = W / t",
        ["P = W t", "P = F t", "P = m a"],
    ),
    (
        "Momentum",
        "p = m v",
        ["p = m a", "p = ½ m v²", "p = F / t"],
    ),
    (
        "Ohm's law",
        "U = R I",
        ["U = I / R", "U = R / I", "U = R I²"],
    ),
    (
        "Electric power",
        "P = U I",
        ["P = U / I", "P = R I", "P = U² I"],
    ),
    (
        "Resistors in series",
        "R = R₁ + R₂",
        ["1/R = R₁ + R₂", "R = R₁ R₂", "R = R₁ R₂ / (R₁ + R₂)²"],
    ),
    (
        "Two resistors in parallel",
        "R = R₁ R₂ / (R₁ + R₂)",
        ["R = R₁ + R₂", "R = (R₁ + R₂) / R₁ R₂", "R = R₁ − R₂"],
    ),
    (
        "Charge in terms of current",
        "Q = I t",
        ["Q = I / t", "Q = U t", "Q = I R"],
    ),
    (
        "Speed of a wave",
        "v = f λ",
        ["v = f / λ", "v = λ / f²", "v = f + λ"],
    ),
    (
        "Period and frequency",
        "T = 1 / f",
        ["T = f", "T = 2π f", "T = f²"],
    ),
    (
        "Centripetal acceleration",
        "a = v² / r",
        ["a = v r", "a = v / r²", "a = r / v²"],
    ),
    (
        "Density",
        "ρ = m / V",
        ["ρ = V / m", "ρ = m V", "ρ = m / V²"],
    ),
    (
        "Pressure",
        "p = F / A",
        ["p = F A", "p = A / F", "p = F / A²"],
    ),
    (
        "Ideal gas law",
        "p V = n R T",
        ["p V = n R / T", "p = n R T V", "p T = n R V"],
    ),
    (
        "Einstein's mass-energy relation",
        "E = m c²",
        ["E = m c", "E = ½ m c²", "E = m² c"],
    ),
    (
        "Photon energy",
        "E = h f",
        ["E = h / f", "E = h f²", "E = f / h"],
    ),
    (
        "Quadratic formula roots of a x² + b x + c = 0",
        "x = (−b ± √(b² − 4ac)) / 2a",
        [
            "x = (b ± √(b² − 4ac)) / 2a",
            "x = (−b ± √(b² + 4ac)) / 2a",
            "x = −b ± √(b² − 4ac) / a",
        ],
    ),
    (
        "Derivative of sin x",
        "cos x",
        ["−cos x", "−sin x", "tan x"],
    ),
    ("Derivative of ln x", "1 / x", ["x", "ln x / x", "e^x"]),
    (
        "Derivative of e^(2x)",
        "2 e^(2x)",
        ["e^(2x)", "2x e^(2x)", "e^(2x) / 2"],
    ),
    (
        "Integral of 1/x",
        "ln|x| + C",
        ["x⁻² + C", "1/x² + C", "e^x + C"],
    ),
    (
        "Integral of cos x",
        "sin x + C",
        ["−sin x + C", "cos x + C", "−cos x + C"],
    ),
    ("sin² x + cos² x", "1", ["0", "2", "sin 2x"]),
    ("Area of a circle", "π r²", ["2π r", "π r", "π d²"]),
    (
        "Volume of a sphere",
        "4/3 π r³",
        ["4 π r²", "π r³", "2/3 π r³"],
    ),
    (
        "Big-O of binary search",
        "O(log n)",
        ["O(n)", "O(n log n)", "O(1)"],
    ),
    (
        "Big-O of merge sort",
        "O(n log n)",
        ["O(n²)", "O(n)", "O(log n)"],
    ),
    (
        "Speed of light (approx.)",
        "3.0 × 10⁸ m/s",
        ["3.0 × 10⁶ m/s", "3.0 × 10¹⁰ m/s", "3.0 × 10⁵ m/s"],
    ),
    (
        "Standard gravity (approx.)",
        "9.81 m/s²",
        ["1.62 m/s²", "98.1 m/s²", "6.67 m/s²"],
    ),
    (
        "Elementary charge (approx.)",
        "1.6 × 10⁻¹⁹ C",
        ["1.6 × 10⁻¹⁵ C", "9.1 × 10⁻³¹ C", "6.6 × 10⁻³⁴ C"],
    ),
    (
        "Avogadro constant (approx.)",
        "6.02 × 10²³ mol⁻¹",
        [
            "6.02 × 10¹⁹ mol⁻¹",
            "6.67 × 10⁻¹¹ mol⁻¹",
            "1.38 × 10⁻²³ mol⁻¹",
        ],
    ),
];
