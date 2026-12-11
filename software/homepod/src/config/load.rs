//! `Config`: finding, reading and saving config.toml, secrets.toml and the run-time state.toml.

use std::path::PathBuf;

#[cfg(test)]
use anyhow::Context;
use anyhow::Result;
use serde::de::DeserializeOwned;
use serde::Serialize;

use super::validate::validate;

#[derive(Debug, Clone, Default)]
pub struct Config {
    table: toml::Table,
    secrets: toml::Table,
    pub dir: PathBuf,
    /// What `validate` found wrong in config.toml at start-up (one sentence each); empty = the file is fine.
    pub problems: Vec<String>,
}

impl Config {
    pub fn load() -> Result<Self> {
        let path = std::env::var_os("HOMEPOD_CONFIG")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let etc = PathBuf::from("/etc/homepod/config.toml");
                if etc.exists() {
                    etc
                } else {
                    dirs::config_dir()
                        .unwrap_or_default()
                        .join("homepod/config.toml")
                }
            });
        let dir = path.parent().map(PathBuf::from).unwrap_or_default();
        let mut problems = Vec::new();
        let mut table = match std::fs::read_to_string(&path) {
            Ok(s) => s.parse::<toml::Table>().unwrap_or_else(|e| {
                // A broken file must not keep the speaker from starting: run on the defaults and say so.
                problems.push(format!(
                    "{}: {}. The whole file is ignored and the defaults are used.",
                    path.display(),
                    e.message().trim()
                ));
                toml::Table::new()
            }),
            Err(_) => toml::Table::new(), // all defaults
        };
        problems.extend(validate(&mut table));
        let secrets = std::fs::read_to_string(dir.join("secrets.toml"))
            .ok()
            .and_then(|s| s.parse::<toml::Table>().ok())
            .unwrap_or_default();
        Ok(Self {
            table,
            secrets,
            dir,
            problems,
        })
    }

    /// A config from TOML text (tests; no files are read).
    #[cfg(test)]
    pub fn from_toml_str(text: &str) -> Result<Self> {
        Ok(Self {
            table: text.parse::<toml::Table>().context("parse config text")?,
            ..Self::default()
        })
    }

    /// A config from TOML text, checked like the real file (tests): the bad keys are dropped and listed in `problems`.
    #[cfg(test)]
    pub fn from_toml_str_checked(text: &str) -> Self {
        let mut table = text.parse::<toml::Table>().unwrap_or_default();
        let problems = validate(&mut table);
        Self {
            table,
            problems,
            ..Self::default()
        }
    }

    /// `[name]` deserialized into T; missing section/fields = T's serde defaults.
    pub fn section<T: DeserializeOwned + Default>(&self, name: &str) -> T {
        match self.table.get(name) {
            Some(v) => v.clone().try_into().unwrap_or_else(|e| {
                tracing::warn!("config [{name}] invalid, using defaults: {e}");
                T::default()
            }),
            None => T::default(),
        }
    }

    pub fn secret(&self, key: &str) -> Option<String> {
        std::env::var(key)
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.secrets
                    .get(key)
                    .and_then(|v| v.as_str())
                    .map(str::to_owned)
            })
    }
}

/// Where HomePod keeps its own data (memory, timers, state.toml, music cache).
pub fn data_dir() -> PathBuf {
    std::env::var_os("HOMEPOD_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::data_dir()
                .unwrap_or_else(|| PathBuf::from("/var/lib"))
                .join("homepod")
        })
}

/// Persist a small piece of run-time state as `<data_dir>/state/<name>.toml`.
pub fn save_state<T: Serialize>(name: &str, value: &T) -> Result<()> {
    let dir = data_dir().join("state");
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!("{name}.toml.tmp"));
    std::fs::write(&tmp, toml::to_string(value)?)?;
    std::fs::rename(tmp, dir.join(format!("{name}.toml")))?;
    Ok(())
}

pub fn load_state<T: DeserializeOwned + Default>(name: &str) -> T {
    std::fs::read_to_string(data_dir().join("state").join(format!("{name}.toml")))
        .ok()
        .and_then(|s| toml::from_str(&s).ok())
        .unwrap_or_default()
}
