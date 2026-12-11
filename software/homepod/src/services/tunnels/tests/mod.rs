//! Tests of `tunnels`: shared fixtures; the cases are in `argv_tests`, `service_tests` and `quick_tests`.

mod argv_tests;
mod quick_tests;
mod service_tests;

use super::*;
use crate::services::tooltypes::{ForwardSpec, SavedCommand};

fn roots() -> Vec<PathBuf> {
    vec![PathBuf::from("/home/u/.ssh"), PathBuf::from("/data/ssh")]
}

fn spec() -> TunnelSpec {
    TunnelSpec {
        id: 0,
        name: "NAS".into(),
        host: "nas.example.org".into(),
        user: "daniel".into(),
        port: 2222,
        forwards: vec![
            ForwardSpec {
                kind: "local".into(),
                bind: "8080".into(),
                target: "localhost:80".into(),
            },
            ForwardSpec {
                kind: "dynamic".into(),
                bind: "127.0.0.1:1080".into(),
                target: String::new(),
            },
            ForwardSpec {
                kind: "remote".into(),
                bind: "9000".into(),
                target: "10.0.0.5:22".into(),
            },
        ],
        key_path: "/home/u/.ssh/id_ed25519".into(),
        expose: false,
        commands: Vec::new(),
    }
}
