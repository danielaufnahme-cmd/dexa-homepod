//! Config: one TOML file (default `/etc/homepod/config.toml`, else `~/.config/homepod/config.toml`,
//! override with `HOMEPOD_CONFIG`). Each module reads ONLY its own section with `section::<T>("name")`,
//! so nobody has to edit a shared struct. Secrets live in a separate file (`secrets.toml`, mode 0600,
//! same folder) read with `secret("ELEVENLABS_API_KEY")`; env vars of the same name win.
//!
//! Settings changed at run time (by voice: 12/24 h, units, night mode, display mode, ...) are written to
//! `state.toml` in the data dir with `save_state`, never to config.toml.

#[cfg(test)]
mod example_tests;
mod keys;
mod load;
mod rules;
mod schema;
mod suggest;
mod validate;

pub use load::{data_dir, load_state, save_state, Config};
pub use validate::announce_problems;
