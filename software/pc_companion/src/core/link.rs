//! Link manager: probes USB then LAN, publishes the chosen link and greets the HomePod.

use std::sync::Arc;
use std::time::Duration;

use dexa_link::ToHomepod;

use super::git::git_sync;
use super::shared::Shared;
use super::ui::{LinkState, UiEvent};
use crate::transport::{self, LinkKind};

pub(super) async fn link_task(shared: Arc<Shared>) {
    let mut last_kind: Option<LinkKind> = None;
    let mut last_base = String::new();
    loop {
        let cfg = shared.cfg();
        let result =
            transport::choose_link(&shared.http, &cfg.usb_url, &cfg.lan_url, cfg.token.expose())
                .await;
        let state = match result {
            Ok(c) => LinkState {
                kind: Some(c.kind),
                base: c.base,
                status: Some(c.status),
                error: None,
            },
            Err(e) => LinkState {
                kind: None,
                base: String::new(),
                status: None,
                error: Some(e.to_string()),
            },
        };
        let changed = shared.state.send_if_modified(|s| {
            let diff = *s != state;
            if diff {
                *s = state.clone();
            }
            diff
        });
        if changed {
            shared.emit(UiEvent::Link(state.clone()));
        }
        if state.kind != last_kind || state.base != last_base {
            match state.kind {
                Some(k) => {
                    shared.log(format!("Connected over {}", k.label()));
                    let _ = shared
                        .post(ToHomepod::Hello {
                            version: env!("CARGO_PKG_VERSION").into(),
                        })
                        .await;
                    if k == LinkKind::Usb {
                        let s = shared.clone();
                        tokio::spawn(async move { git_sync(&s, 0).await });
                    }
                }
                None => shared.log("HomePod not reachable"),
            }
            last_kind = state.kind;
            last_base = state.base.clone();
        }
        let secs = if state.kind.is_some() {
            cfg.probe_interval_secs
        } else {
            3
        };
        tokio::time::sleep(Duration::from_secs(secs.clamp(1, 60))).await;
    }
}
