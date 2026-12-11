//! #U2 Package & delivery tracker.
//!
//! Parcels come from shipping emails (scanned every few minutes through `services/email.rs`) or are
//! added by hand (voice tool, Web Panel). They are kept in `<data_dir>/state/packages.json`.
//!
//! Status changes come from later emails about the same tracking number and, where a carrier has a
//! public JSON tracking answer, from polling it. Amazon and UPS block scraping, and DHL needs a
//! `DHL_API_KEY` secret: without live tracking a parcel simply keeps its last known status.
//!
//! Everything read from an email is data only: it is searched for numbers and keywords, never run.
mod service;
mod shipping_email;
mod status;
mod summary;
mod tracking;
mod worker;

// Every public name of the former single-file module stays reachable as `packages::<name>`; some are only used by tests.
#[allow(unused_imports)]
pub use service::PackageService;
#[allow(unused_imports)]
pub use shipping_email::{extract_label, looks_like_shipping, parse_shipping_email, Extracted};
#[allow(unused_imports)]
pub use status::{parse_status, should_advance, status_from_text, status_from_tracking_json};
#[allow(unused_imports)]
pub use summary::{headline, spoken_list, track_url};
#[allow(unused_imports)]
pub use tracking::{carrier_hint, carrier_of_number, find_tracking};
#[allow(unused_imports)]
pub use worker::{poll_carriers, scan_email, spawn};

#[cfg(test)]
mod tests;
