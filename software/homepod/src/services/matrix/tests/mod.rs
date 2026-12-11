//! Tests of the Matrix bot: password gate, parsing, message flow and voice calls.

use super::*;
use std::collections::VecDeque;
use std::sync::atomic::AtomicUsize;

struct FakeHost {
    asked: AtomicUsize,
    restarts: AtomicUsize,
}

impl Host for FakeHost {
    fn status(&self) -> String {
        "status-ok".into()
    }
    fn temps(&self) -> String {
        "temps-ok".into()
    }
    fn hotspot(&self, on: bool) -> Fut<Result<String>> {
        Box::pin(async move { Ok(format!("hotspot {on}")) })
    }
    fn backup(&self) -> Fut<Result<String>> {
        Box::pin(async { Ok("backup started".into()) })
    }
    fn pc_on(&self) -> Fut<Result<String>> {
        Box::pin(async { Ok("woke".into()) })
    }
    fn pc_restart(&self) -> Fut<Result<String>> {
        self.restarts.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok("restarting".into()) })
    }
    fn ask(&self, text: String) -> Fut<Result<String>> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move { Ok(format!("answer to: {text}")) })
    }
}

/// A tiny homeserver that records every request line and body, and answers 200 {}.
async fn mock_server() -> (String, Arc<Mutex<Vec<(String, String)>>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let log = Arc::new(Mutex::new(Vec::new()));
    let log2 = log.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = listener.accept().await else {
                break;
            };
            let log = log2.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                loop {
                    let n = s.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    let text = String::from_utf8_lossy(&buf).into_owned();
                    if let Some(i) = text.find("\r\n\r\n") {
                        let len = text
                            .to_lowercase()
                            .split("content-length:")
                            .nth(1)
                            .and_then(|r| r.split("\r\n").next())
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        if buf.len() >= i + 4 + len {
                            let line = text.lines().next().unwrap_or("").to_owned();
                            log.lock().unwrap().push((line, text[i + 4..].to_owned()));
                            break;
                        }
                    }
                }
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").await;
            });
        }
    });
    (base, log)
}

fn bot(base: String, hash: Option<&str>, host: Arc<FakeHost>, dir: &Path) -> Matrix {
    let cfg = MatrixConfig {
        owner: "@me:x".into(),
        user_id: "@dexa:x".into(),
        ..MatrixConfig::default()
    };
    Matrix::new(
        cfg,
        "tok_secret".into(),
        hash.and_then(parse_stored_hash),
        host,
        Arc::new(LaterQueue::new_in(dir)),
        Bus::new(),
        &dir.join("state"),
        base,
        None,
    )
}

fn msg(sender: &str, body: &str) -> Incoming {
    Incoming {
        room: "!r:x".into(),
        sender: sender.into(),
        event_id: "$e1".into(),
        body: body.into(),
    }
}

mod call_events;
mod call_rig;
mod calls;
mod message_flow;
mod rules;
