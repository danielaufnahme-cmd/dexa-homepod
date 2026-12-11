//! The HomePod stream: reads frames from the active link and dispatches each message.

use std::sync::Arc;
use std::time::Duration;

use dexa_link::{decode_line, ToPc};
use tokio::sync::mpsc;

use super::handler::handle_message;
use super::shared::Shared;
use crate::transport;

pub(super) async fn stream_task(shared: Arc<Shared>, out: mpsc::UnboundedSender<ToPc>) {
    let mut rx = shared.state.subscribe();
    loop {
        let base = {
            let st = rx.borrow_and_update();
            st.kind.map(|_| st.base.clone())
        };
        let Some(base) = base else {
            if rx.changed().await.is_err() {
                return;
            }
            continue;
        };
        let token = shared.cfg().token.expose().to_string();
        let out2 = out.clone();
        let reader =
            transport::read_stream(
                &shared.stream_http,
                &base,
                &token,
                move |line| match decode_line::<ToPc>(&line) {
                    Ok(f) => {
                        let _ = out2.send(f.msg);
                    }
                    Err(e) => tracing::warn!("ignoring bad frame: {e}"),
                },
            );
        tokio::select! {
            r = reader => {
                if let Err(e) = r { tracing::debug!("stream ended: {e}"); }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            // Link switched: reconnect on the new base.
            _ = async {
                loop {
                    if rx.changed().await.is_err() { return; }
                    let cur = { let st = rx.borrow(); st.kind.map(|_| st.base.clone()) };
                    if cur.as_deref() != Some(base.as_str()) { return; }
                }
            } => {}
        }
    }
}

pub(super) async fn dispatch_task(shared: Arc<Shared>, mut rx: mpsc::UnboundedReceiver<ToPc>) {
    while let Some(msg) = rx.recv().await {
        let s = shared.clone();
        tokio::spawn(async move { handle_message(&s, msg).await });
    }
}
