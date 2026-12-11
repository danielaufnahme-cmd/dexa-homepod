//! Stand-in for other operating systems: every request reports "no GPIO hardware".

use std::path::PathBuf;

use anyhow::Result;

use super::types::{Edge, EdgeEvent, Pull};

pub struct Chip {
    pub path: PathBuf,
    pub label: String,
}

impl Chip {
    pub fn open_path(_: &Path) -> Result<Self> {
        anyhow::bail!("GPIO character devices exist on Linux only")
    }
    pub fn list() -> Vec<(PathBuf, String)> {
        Vec::new()
    }
    pub fn request_inputs(&self, _: &[u32], _: Pull, _: Edge, _: &str) -> Result<Lines> {
        anyhow::bail!("no GPIO on this OS")
    }
    pub fn request_output(&self, _: u32, _: bool, _: &str) -> Result<Lines> {
        anyhow::bail!("no GPIO on this OS")
    }
}

pub struct Lines {
    offsets: Vec<u32>,
}

impl Lines {
    pub fn values(&self) -> Result<u64> {
        anyhow::bail!("no GPIO on this OS")
    }
    pub fn get(&self, _: usize) -> Result<bool> {
        anyhow::bail!("no GPIO on this OS")
    }
    pub fn set(&self, _: usize, _: bool) -> Result<()> {
        anyhow::bail!("no GPIO on this OS")
    }
    pub fn read_events(&self) -> Vec<EdgeEvent> {
        Vec::new()
    }
    pub fn wait_event(&self, _: i32) -> bool {
        false
    }
}
