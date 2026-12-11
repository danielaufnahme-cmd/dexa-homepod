//! Helpers shared by the cinema tests: a scratch directory and a service on a fake player.

use super::*;

pub(super) fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("homepod-cinema-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

pub(super) fn service(dir: &Path) -> (Arc<CinemaService>, tokio::sync::broadcast::Receiver<Event>) {
    let bus = Bus::new();
    let rx = bus.subscribe();
    let cfg = crate::config::Config::from_toml_str("").unwrap();
    (
        Arc::new(CinemaService::new_in(
            bus,
            &cfg,
            dir,
            tokio::runtime::Handle::current(),
        )),
        rx,
    )
}
