//! Offline data of the Study Hub: periodic table, physical constants, identity and calculus tables, the formula & unit drill
//! bank and the algorithm problem bank. Nothing here needs the network or the model.

use super::schooltypes::HubBlock;

// ---- periodic table ------------------------------------------------------------------------------------------------

/// (Z, symbol, name, standard atomic mass, group). Group 0 = f-block (lanthanides and actinides).
pub const ELEMENTS: [(u8, &str, &str, f32, u8); 118] = [
    (1, "H", "Hydrogen", 1.008, 1),
    (2, "He", "Helium", 4.0026, 18),
    (3, "Li", "Lithium", 6.94, 1),
    (4, "Be", "Beryllium", 9.0122, 2),
    (5, "B", "Boron", 10.81, 13),
    (6, "C", "Carbon", 12.011, 14),
    (7, "N", "Nitrogen", 14.007, 15),
    (8, "O", "Oxygen", 15.999, 16),
    (9, "F", "Fluorine", 18.998, 17),
    (10, "Ne", "Neon", 20.180, 18),
    (11, "Na", "Sodium", 22.990, 1),
    (12, "Mg", "Magnesium", 24.305, 2),
    (13, "Al", "Aluminium", 26.982, 13),
    (14, "Si", "Silicon", 28.085, 14),
    (15, "P", "Phosphorus", 30.974, 15),
    (16, "S", "Sulfur", 32.06, 16),
    (17, "Cl", "Chlorine", 35.45, 17),
    (18, "Ar", "Argon", 39.948, 18),
    (19, "K", "Potassium", 39.098, 1),
    (20, "Ca", "Calcium", 40.078, 2),
    (21, "Sc", "Scandium", 44.956, 3),
    (22, "Ti", "Titanium", 47.867, 4),
    (23, "V", "Vanadium", 50.942, 5),
    (24, "Cr", "Chromium", 51.996, 6),
    (25, "Mn", "Manganese", 54.938, 7),
    (26, "Fe", "Iron", 55.845, 8),
    (27, "Co", "Cobalt", 58.933, 9),
    (28, "Ni", "Nickel", 58.693, 10),
    (29, "Cu", "Copper", 63.546, 11),
    (30, "Zn", "Zinc", 65.38, 12),
    (31, "Ga", "Gallium", 69.723, 13),
    (32, "Ge", "Germanium", 72.630, 14),
    (33, "As", "Arsenic", 74.922, 15),
    (34, "Se", "Selenium", 78.971, 16),
    (35, "Br", "Bromine", 79.904, 17),
    (36, "Kr", "Krypton", 83.798, 18),
    (37, "Rb", "Rubidium", 85.468, 1),
    (38, "Sr", "Strontium", 87.62, 2),
    (39, "Y", "Yttrium", 88.906, 3),
    (40, "Zr", "Zirconium", 91.224, 4),
    (41, "Nb", "Niobium", 92.906, 5),
    (42, "Mo", "Molybdenum", 95.95, 6),
    (43, "Tc", "Technetium", 98.0, 7),
    (44, "Ru", "Ruthenium", 101.07, 8),
    (45, "Rh", "Rhodium", 102.91, 9),
    (46, "Pd", "Palladium", 106.42, 10),
    (47, "Ag", "Silver", 107.87, 11),
    (48, "Cd", "Cadmium", 112.41, 12),
    (49, "In", "Indium", 114.82, 13),
    (50, "Sn", "Tin", 118.71, 14),
    (51, "Sb", "Antimony", 121.76, 15),
    (52, "Te", "Tellurium", 127.60, 16),
    (53, "I", "Iodine", 126.90, 17),
    (54, "Xe", "Xenon", 131.29, 18),
    (55, "Cs", "Caesium", 132.91, 1),
    (56, "Ba", "Barium", 137.33, 2),
    (57, "La", "Lanthanum", 138.91, 0),
    (58, "Ce", "Cerium", 140.12, 0),
    (59, "Pr", "Praseodymium", 140.91, 0),
    (60, "Nd", "Neodymium", 144.24, 0),
    (61, "Pm", "Promethium", 145.0, 0),
    (62, "Sm", "Samarium", 150.36, 0),
    (63, "Eu", "Europium", 151.96, 0),
    (64, "Gd", "Gadolinium", 157.25, 0),
    (65, "Tb", "Terbium", 158.93, 0),
    (66, "Dy", "Dysprosium", 162.50, 0),
    (67, "Ho", "Holmium", 164.93, 0),
    (68, "Er", "Erbium", 167.26, 0),
    (69, "Tm", "Thulium", 168.93, 0),
    (70, "Yb", "Ytterbium", 173.05, 0),
    (71, "Lu", "Lutetium", 174.97, 0),
    (72, "Hf", "Hafnium", 178.49, 4),
    (73, "Ta", "Tantalum", 180.95, 5),
    (74, "W", "Tungsten", 183.84, 6),
    (75, "Re", "Rhenium", 186.21, 7),
    (76, "Os", "Osmium", 190.23, 8),
    (77, "Ir", "Iridium", 192.22, 9),
    (78, "Pt", "Platinum", 195.08, 10),
    (79, "Au", "Gold", 196.97, 11),
    (80, "Hg", "Mercury", 200.59, 12),
    (81, "Tl", "Thallium", 204.38, 13),
    (82, "Pb", "Lead", 207.2, 14),
    (83, "Bi", "Bismuth", 208.98, 15),
    (84, "Po", "Polonium", 209.0, 16),
    (85, "At", "Astatine", 210.0, 17),
    (86, "Rn", "Radon", 222.0, 18),
    (87, "Fr", "Francium", 223.0, 1),
    (88, "Ra", "Radium", 226.0, 2),
    (89, "Ac", "Actinium", 227.0, 0),
    (90, "Th", "Thorium", 232.04, 0),
    (91, "Pa", "Protactinium", 231.04, 0),
    (92, "U", "Uranium", 238.03, 0),
    (93, "Np", "Neptunium", 237.0, 0),
    (94, "Pu", "Plutonium", 244.0, 0),
    (95, "Am", "Americium", 243.0, 0),
    (96, "Cm", "Curium", 247.0, 0),
    (97, "Bk", "Berkelium", 247.0, 0),
    (98, "Cf", "Californium", 251.0, 0),
    (99, "Es", "Einsteinium", 252.0, 0),
    (100, "Fm", "Fermium", 257.0, 0),
    (101, "Md", "Mendelevium", 258.0, 0),
    (102, "No", "Nobelium", 259.0, 0),
    (103, "Lr", "Lawrencium", 266.0, 0),
    (104, "Rf", "Rutherfordium", 267.0, 4),
    (105, "Db", "Dubnium", 268.0, 5),
    (106, "Sg", "Seaborgium", 269.0, 6),
    (107, "Bh", "Bohrium", 270.0, 7),
    (108, "Hs", "Hassium", 277.0, 8),
    (109, "Mt", "Meitnerium", 278.0, 9),
    (110, "Ds", "Darmstadtium", 281.0, 10),
    (111, "Rg", "Roentgenium", 282.0, 11),
    (112, "Cn", "Copernicium", 285.0, 12),
    (113, "Nh", "Nihonium", 286.0, 13),
    (114, "Fl", "Flerovium", 289.0, 14),
    (115, "Mc", "Moscovium", 290.0, 15),
    (116, "Lv", "Livermorium", 293.0, 16),
    (117, "Ts", "Tennessine", 294.0, 17),
    (118, "Og", "Oganesson", 294.0, 18),
];

/// Period (row) of an element by its atomic number.
pub fn period_of(z: u8) -> u8 {
    match z {
        0..=2 => 1,
        3..=10 => 2,
        11..=18 => 3,
        19..=36 => 4,
        37..=54 => 5,
        55..=86 => 6,
        _ => 7,
    }
}

/// Table rows of the elements of one period (`0` = all 118), each `Z \t symbol \t name \t mass \t group \t period`.
pub fn element_rows(period: u8) -> Vec<HubBlock> {
    ELEMENTS
        .iter()
        .filter(|e| period == 0 || period_of(e.0) == period)
        .map(|&(z, sym, name, mass, group)| {
            let g = if group == 0 {
                "f".to_string()
            } else {
                group.to_string()
            };
            HubBlock::new(
                "row",
                format!("{z}\t{sym}\t{name}\t{mass}\t{g}\t{}", period_of(z)),
            )
        })
        .collect()
}

// ---- constants -----------------------------------------------------------------------------------------------------

/// (name, symbol, value as text, unit, exact by the 2019 SI definition). CODATA 2019 / SI 2019.
pub const CONSTANTS: [(&str, &str, &str, &str, bool); 16] = [
    ("Speed of light in vacuum", "c", "299 792 458", "m/s", true),
    (
        "Newtonian gravitational constant",
        "G",
        "6.674 30e-11",
        "m^3 kg^-1 s^-2",
        false,
    ),
    ("Planck constant", "h", "6.626 070 15e-34", "J s", true),
    (
        "Reduced Planck constant",
        "hbar",
        "1.054 571 817e-34",
        "J s",
        false,
    ),
    ("Boltzmann constant", "k_B", "1.380 649e-23", "J/K", true),
    ("Avogadro constant", "N_A", "6.022 140 76e23", "1/mol", true),
    ("Elementary charge", "e", "1.602 176 634e-19", "C", true),
    (
        "Molar gas constant",
        "R",
        "8.314 462 618",
        "J mol^-1 K^-1",
        false,
    ),
    ("Electron mass", "m_e", "9.109 383 7015e-31", "kg", false),
    ("Proton mass", "m_p", "1.672 621 923 69e-27", "kg", false),
    (
        "Vacuum permittivity",
        "eps_0",
        "8.854 187 8128e-12",
        "F/m",
        false,
    ),
    (
        "Vacuum permeability",
        "mu_0",
        "1.256 637 062 12e-6",
        "N/A^2",
        false,
    ),
    (
        "Stefan-Boltzmann constant",
        "sigma",
        "5.670 374 419e-8",
        "W m^-2 K^-4",
        false,
    ),
    ("Faraday constant", "F", "96 485.332 12", "C/mol", false),
    ("Standard gravity", "g_n", "9.806 65", "m/s^2", true),
    ("Standard atmosphere", "atm", "101 325", "Pa", true),
];

pub fn constant_rows() -> Vec<HubBlock> {
    CONSTANTS
        .iter()
        .map(|&(name, sym, val, unit, exact)| {
            HubBlock::new(
                "row",
                format!(
                    "{name}\t{sym}\t{val}\t{unit}\t{}",
                    if exact { "exact" } else { "" }
                ),
            )
        })
        .collect()
}

// ---- identities and tables -----------------------------------------------------------------------------------------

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

// ---- formula & unit drill bank ---------------------------------------------------------------------------------------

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

// ---- algorithm problem bank ----------------------------------------------------------------------------------------

pub struct AlgoProblem {
    pub id: &'static str,
    pub title: &'static str,
    pub statement: &'static str,
    /// The reference approach, for offline use and as the answer key for the model.
    pub ideal: &'static str,
    pub edges: &'static str,
    pub big_o: &'static str,
}

pub const ALGO_BANK: [AlgoProblem; 14] = [
    AlgoProblem { id: "two-sum", title: "Two Sum", statement: "Given an array of integers and a target, return the indices of two numbers that add up to the target.", ideal: "One pass with a hash map from value to index: for each x look up target - x.", edges: "Empty array, one element, duplicates (3 + 3 = 6), negatives, no solution.", big_o: "O(n) time, O(n) space" },
    AlgoProblem { id: "valid-parens", title: "Valid Parentheses", statement: "Given a string of ()[]{} decide whether the brackets are balanced and correctly nested.", ideal: "A stack: push openers, on a closer pop and compare; the stack must be empty at the end.", edges: "Empty string, a closer first, odd length, interleaved types.", big_o: "O(n) time, O(n) space" },
    AlgoProblem { id: "reverse-list", title: "Reverse a Linked List", statement: "Reverse a singly linked list in place.", ideal: "Walk with prev/curr/next pointers and flip each link.", edges: "Empty list, one node, two nodes.", big_o: "O(n) time, O(1) space" },
    AlgoProblem { id: "binary-search", title: "Binary Search", statement: "Find a target in a sorted array, return its index or -1.", ideal: "Keep lo/hi, compare the middle, halve the range; use mid = lo + (hi - lo) / 2.", edges: "Empty array, target smaller or larger than all, duplicates, integer overflow of lo + hi.", big_o: "O(log n) time, O(1) space" },
    AlgoProblem { id: "max-subarray", title: "Maximum Subarray", statement: "Find the contiguous subarray with the largest sum.", ideal: "Kadane: best ending here = max(x, best + x); track the global maximum.", edges: "All negative numbers, one element, empty input.", big_o: "O(n) time, O(1) space" },
    AlgoProblem { id: "anagrams", title: "Group Anagrams", statement: "Group a list of words so that anagrams are together.", ideal: "Key each word by its sorted letters (or a 26-count tuple) in a hash map.", edges: "Empty strings, one word, upper/lower case, unicode.", big_o: "O(n k log k) time, O(n k) space" },
    AlgoProblem { id: "fib", title: "Fibonacci", statement: "Compute the n-th Fibonacci number efficiently.", ideal: "Iterate with two variables (or memoise); fast doubling gives O(log n).", edges: "n = 0, n = 1, large n overflow, negative n.", big_o: "O(n) time, O(1) space" },
    AlgoProblem { id: "merge-intervals", title: "Merge Intervals", statement: "Merge all overlapping intervals in a list.", ideal: "Sort by start, then sweep and extend the last interval while the next start <= its end.", edges: "Empty list, touching intervals [1,2],[2,3], nested intervals, unsorted input.", big_o: "O(n log n) time, O(n) space" },
    AlgoProblem { id: "bfs-grid", title: "Shortest Path in a Grid", statement: "Find the shortest path length from the top-left to the bottom-right of a grid with walls.", ideal: "Breadth-first search with a queue and a visited set, counting levels.", edges: "Start or end is a wall, 1x1 grid, no path, large open grid.", big_o: "O(rows * cols) time and space" },
    AlgoProblem { id: "lru", title: "LRU Cache", statement: "Design a cache with get and put in O(1) that evicts the least recently used item.", ideal: "Hash map plus doubly linked list: move a node to the front on use, evict from the tail.", edges: "Capacity 1, updating an existing key, get of a missing key.", big_o: "O(1) per operation, O(capacity) space" },
    AlgoProblem { id: "palindrome", title: "Longest Palindromic Substring", statement: "Return the longest palindromic substring of a string.", ideal: "Expand around each of the 2n - 1 centres; Manacher gives O(n).", edges: "Empty string, one character, all equal characters, even-length palindromes.", big_o: "O(n²) time, O(1) space" },
    AlgoProblem { id: "cycle", title: "Cycle in a Linked List", statement: "Decide whether a linked list has a cycle, using O(1) extra memory.", ideal: "Floyd's tortoise and hare: slow moves 1, fast moves 2; they meet iff there is a cycle.", edges: "Empty list, one node pointing to itself, long tail before the cycle.", big_o: "O(n) time, O(1) space" },
    AlgoProblem { id: "topk", title: "Top K Frequent Elements", statement: "Return the k most frequent elements of an array.", ideal: "Count with a hash map, then a min-heap of size k (or bucket sort by frequency).", edges: "k larger than the number of distinct values, ties, empty array.", big_o: "O(n log k) time, O(n) space" },
    AlgoProblem { id: "knapsack", title: "0/1 Knapsack", statement: "Given item weights and values and a capacity, maximise the total value.", ideal: "Dynamic programming over capacity: dp[w] = max(dp[w], dp[w - wt] + val), iterating w downwards.", edges: "Capacity 0, item heavier than capacity, all items fit, zero values.", big_o: "O(n * W) time, O(W) space" },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_periodic_table_is_complete() {
        assert_eq!(ELEMENTS.len(), 118);
        for (i, e) in ELEMENTS.iter().enumerate() {
            assert_eq!(e.0 as usize, i + 1);
        }
        let mut syms: Vec<&str> = ELEMENTS.iter().map(|e| e.1).collect();
        syms.sort_unstable();
        syms.dedup();
        assert_eq!(syms.len(), 118);
        assert_eq!(ELEMENTS[25].1, "Fe");
        assert_eq!(period_of(118), 7);
        assert_eq!(period_of(26), 4);
        assert_eq!(element_rows(1).len(), 2);
        assert_eq!(element_rows(2).len(), 8);
        assert_eq!(element_rows(0).len(), 118);
    }

    #[test]
    fn the_si_defining_constants_are_exact() {
        let get = |s: &str| CONSTANTS.iter().find(|c| c.1 == s).unwrap();
        assert_eq!(get("c").2, "299 792 458");
        assert_eq!(get("h").2, "6.626 070 15e-34");
        assert_eq!(get("e").2, "1.602 176 634e-19");
        assert_eq!(get("k_B").2, "1.380 649e-23");
        assert_eq!(get("N_A").2, "6.022 140 76e23");
        assert!(get("c").4 && get("h").4 && get("e").4 && get("k_B").4 && get("N_A").4);
        assert!(!get("G").4);
        assert_eq!(get("G").2, "6.674 30e-11");
    }

    #[test]
    fn every_reference_section_has_content() {
        for (id, _) in REF_SECTIONS {
            assert!(!reference_blocks(id).is_empty(), "{id}");
        }
        assert_eq!(reference_blocks("periodic:1").len(), 3);
    }

    #[test]
    fn the_banks_are_big_enough_and_well_formed() {
        assert!(DRILL_BANK.len() >= 40);
        assert!(ALGO_BANK.len() >= 12);
        for (q, ok, wrong) in DRILL_BANK {
            assert!(!q.is_empty() && !ok.is_empty());
            assert!(
                wrong.iter().all(|w| w != &ok),
                "{q}: a wrong answer equals the right one"
            );
            let mut all = vec![ok, wrong[0], wrong[1], wrong[2]];
            all.sort_unstable();
            all.dedup();
            assert_eq!(all.len(), 4, "{q}: duplicate options");
        }
    }
}
