//! Offline data of the Study Hub: periodic table, physical constants, identity and calculus tables, the formula & unit drill
//! bank and the algorithm problem bank. Nothing here needs the network or the model.

mod algo_bank;
mod constants;
mod drill_bank;
mod elements;
mod tables;

#[allow(unused_imports)]
pub use algo_bank::*;
#[allow(unused_imports)]
pub use constants::*;
#[allow(unused_imports)]
pub use drill_bank::*;
#[allow(unused_imports)]
pub use elements::*;
#[allow(unused_imports)]
pub use tables::*;

#[cfg(test)]
mod tests;
