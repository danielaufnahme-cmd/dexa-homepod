//! Physical constants for the Study Hub.

use crate::services::schooltypes::HubBlock;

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
