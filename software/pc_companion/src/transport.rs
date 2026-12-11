//! HTTP transport to the HomePod: link choice (USB first, then LAN), status
//! probe, event posting and the line splitter for the HomePod -> PC stream.

use std::time::Duration;

use dexa_link::{
    encode_line, Frame, HomepodStatus, ToHomepod, MAX_FRAME_BYTES, PATH_EVENT, PATH_STATUS,
    PATH_STREAM, TOKEN_HEADER,
};
use futures_util::StreamExt;

/// Which physical path is in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind {
    /// USB-C gadget network.
    Usb,
    /// LAN or Tailscale.
    Lan,
}

impl LinkKind {
    /// Label for the UI.
    pub fn label(self) -> &'static str {
        match self {
            LinkKind::Usb => "USB-C",
            LinkKind::Lan => "LAN / Tailscale",
        }
    }
}

/// Why a probe failed.
#[derive(Debug, Clone, PartialEq)]
pub enum ProbeError {
    /// Connection refused, timeout, DNS failure.
    Unreachable(String),
    /// The HomePod answered 401/403: wrong or missing token.
    Unauthorized,
    /// Something answered but not like a HomePod.
    BadResponse(String),
}

impl std::fmt::Display for ProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProbeError::Unreachable(e) => write!(f, "not reachable ({e})"),
            ProbeError::Unauthorized => write!(f, "pairing token rejected"),
            ProbeError::BadResponse(e) => write!(f, "unexpected answer ({e})"),
        }
    }
}

/// A working link.
#[derive(Debug, Clone, PartialEq)]
pub struct Chosen {
    /// USB or LAN.
    pub kind: LinkKind,
    /// Base URL without trailing slash.
    pub base: String,
    /// Status answer of the probe.
    pub status: HomepodStatus,
}

/// Join a base URL and a path.
pub fn url(base: &str, path: &str) -> String {
    format!("{}{}", base.trim_end_matches('/'), path)
}

/// Client for short requests.
pub fn short_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_millis(1500))
        .timeout(Duration::from_secs(30))
        .build()
        .expect("http client")
}

/// Client for the endless stream: no total timeout.
pub fn stream_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_millis(1500))
        .build()
        .expect("http client")
}

/// `GET /api/status` with a short timeout.
pub async fn probe(
    http: &reqwest::Client,
    base: &str,
    token: &str,
) -> Result<HomepodStatus, ProbeError> {
    let resp = http
        .get(url(base, PATH_STATUS))
        .header(TOKEN_HEADER, token)
        .timeout(Duration::from_millis(2500))
        .send()
        .await
        .map_err(|e| ProbeError::Unreachable(short_err(&e)))?;
    match resp.status().as_u16() {
        200 => resp
            .json::<HomepodStatus>()
            .await
            .map_err(|e| ProbeError::BadResponse(short_err(&e))),
        401 | 403 => Err(ProbeError::Unauthorized),
        s => Err(ProbeError::BadResponse(format!("HTTP {s}"))),
    }
}

/// Try USB first, then LAN. Called again on every probe round, so the link
/// falls back to LAN when USB disappears and returns to USB when it is back.
/// On failure the error of the last tried link is returned.
pub async fn choose_link(
    http: &reqwest::Client,
    usb_url: &str,
    lan_url: &str,
    token: &str,
) -> Result<Chosen, ProbeError> {
    let mut last = ProbeError::Unreachable("no URL configured".into());
    for (kind, base) in [(LinkKind::Usb, usb_url), (LinkKind::Lan, lan_url)] {
        if base.trim().is_empty() {
            continue;
        }
        match probe(http, base, token).await {
            Ok(status) => {
                return Ok(Chosen {
                    kind,
                    base: base.trim_end_matches('/').to_string(),
                    status,
                })
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// `POST /api/link/event`.
pub async fn post_event(
    http: &reqwest::Client,
    base: &str,
    token: &str,
    msg: &ToHomepod,
) -> Result<(), String> {
    let body = encode_line(&Frame::new(msg.clone())).map_err(|e| e.to_string())?;
    let resp = http
        .post(url(base, PATH_EVENT))
        .header(TOKEN_HEADER, token)
        .header("Content-Type", "application/json")
        .body(body)
        .send()
        .await
        .map_err(|e| short_err(&e))?;
    if resp.status().is_success() {
        Ok(())
    } else {
        Err(format!("HTTP {}", resp.status().as_u16()))
    }
}

/// Open `GET /api/link/stream` and forward each line until the stream ends,
/// errors, or stays silent for 45 s (the HomePod pings every ~15 s).
pub async fn read_stream(
    http: &reqwest::Client,
    base: &str,
    token: &str,
    mut on_line: impl FnMut(String),
) -> Result<(), String> {
    let resp = http
        .get(url(base, PATH_STREAM))
        .header(TOKEN_HEADER, token)
        .send()
        .await
        .map_err(|e| short_err(&e))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let mut stream = resp.bytes_stream();
    let mut buf = LineBuffer::default();
    loop {
        match tokio::time::timeout(Duration::from_secs(45), stream.next()).await {
            Err(_) => return Err("stream silent for 45 s".into()),
            Ok(None) => return Err("stream closed".into()),
            Ok(Some(Err(e))) => return Err(short_err(&e)),
            Ok(Some(Ok(chunk))) => {
                for line in buf.push(&chunk)? {
                    on_line(line);
                }
            }
        }
    }
}

/// Error text without the URL (which may contain a host the user considers private).
fn short_err(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "timeout".into()
    } else if e.is_connect() {
        "connection failed".into()
    } else if e.is_decode() {
        "bad body".into()
    } else {
        "request failed".into()
    }
}

/// Splits a byte stream into newline-terminated lines with a size cap.
#[derive(Default)]
pub struct LineBuffer {
    buf: Vec<u8>,
}

impl LineBuffer {
    /// Add bytes; returns the complete non-empty lines.
    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for &b in chunk {
            if b == b'\n' {
                if !self.buf.is_empty() {
                    out.push(String::from_utf8_lossy(&self.buf).into_owned());
                    self.buf.clear();
                }
            } else {
                self.buf.push(b);
                if self.buf.len() > MAX_FRAME_BYTES {
                    self.buf.clear();
                    return Err("stream line too long".into());
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
pub mod testutil {
    //! Tiny HTTP server on 127.0.0.1 for tests.
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Requests seen by a mock: (request head text, body text).
    pub type Seen = Arc<Mutex<Vec<(String, String)>>>;

    /// Start a server; `handler(head, body) -> (status, body)`. Returns base URL.
    pub async fn serve(
        handler: impl Fn(&str, &str) -> (u16, String) + Send + Sync + 'static,
    ) -> (String, Seen) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen: Seen = Arc::default();
        let seen2 = seen.clone();
        let handler = Arc::new(handler);
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    return;
                };
                let handler = handler.clone();
                let seen = seen2.clone();
                tokio::spawn(async move {
                    let mut data = Vec::new();
                    let mut tmp = [0u8; 4096];
                    loop {
                        let n = sock.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        data.extend_from_slice(&tmp[..n]);
                        let text = String::from_utf8_lossy(&data).to_string();
                        if let Some(pos) = text.find("\r\n\r\n") {
                            let head = &text[..pos];
                            let len = head
                                .lines()
                                .find_map(|l| {
                                    l.to_ascii_lowercase()
                                        .strip_prefix("content-length:")
                                        .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                                })
                                .unwrap_or(0);
                            if text.len() >= pos + 4 + len {
                                break;
                            }
                        }
                    }
                    let text = String::from_utf8_lossy(&data).to_string();
                    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
                    seen.lock()
                        .unwrap()
                        .push((head.to_string(), body.to_string()));
                    let (status, resp) = handler(head, body);
                    let out = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}",
                        resp.len()
                    );
                    let _ = sock.write_all(out.as_bytes()).await;
                    let _ = sock.shutdown().await;
                });
            }
        });
        (base, seen)
    }

    /// A mock HomePod that accepts the token `tok`.
    pub async fn homepod(tok: &'static str) -> (String, Seen) {
        serve(move |head, _| {
            let ok = head
                .to_ascii_lowercase()
                .contains(&format!("x-dexa-token: {tok}"));
            if !ok {
                return (401, "{}".into());
            }
            if head.starts_with("GET /api/status") {
                (
                    200,
                    r#"{"protocol":1,"name":"homepod","battery_percent":77}"#.into(),
                )
            } else if head.starts_with("POST /api/link/event") {
                (204, String::new())
            } else {
                (404, String::new())
            }
        })
        .await
    }

    /// A URL on 127.0.0.1 where nothing listens.
    pub async fn dead_url() -> String {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a = l.local_addr().unwrap();
        drop(l);
        format!("http://{a}")
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::*;
    use super::*;
    use dexa_link::ToPc;

    #[tokio::test]
    async fn usb_wins_when_both_are_up() {
        let (usb, _) = homepod("tok").await;
        let (lan, _) = homepod("tok").await;
        let c = choose_link(&short_client(), &usb, &lan, "tok")
            .await
            .unwrap();
        assert_eq!(c.kind, LinkKind::Usb);
        assert_eq!(c.base, usb);
        assert_eq!(c.status.battery_percent, Some(77));
    }

    #[tokio::test]
    async fn falls_back_to_lan_then_returns_to_usb() {
        let (lan, _) = homepod("tok").await;
        let dead = dead_url().await;
        let http = short_client();
        let c = choose_link(&http, &dead, &lan, "tok").await.unwrap();
        assert_eq!(c.kind, LinkKind::Lan);
        // USB appears: next probe round goes back to it.
        let (usb, _) = homepod("tok").await;
        let c = choose_link(&http, &usb, &lan, "tok").await.unwrap();
        assert_eq!(c.kind, LinkKind::Usb);
    }

    #[tokio::test]
    async fn nothing_reachable_is_an_error() {
        let a = dead_url().await;
        let b = dead_url().await;
        let e = choose_link(&short_client(), &a, &b, "tok")
            .await
            .unwrap_err();
        assert!(matches!(e, ProbeError::Unreachable(_)));
    }

    #[tokio::test]
    async fn wrong_token_is_reported_not_connected() {
        let (usb, _) = homepod("right").await;
        let dead = dead_url().await;
        let e = choose_link(&short_client(), &usb, &dead, "wrong")
            .await
            .unwrap_err();
        // last tried link was the dead LAN one; probe USB alone to see the 401.
        assert!(matches!(e, ProbeError::Unreachable(_)));
        assert_eq!(
            probe(&short_client(), &usb, "wrong").await.unwrap_err(),
            ProbeError::Unauthorized
        );
    }

    #[tokio::test]
    async fn token_header_is_sent_and_event_body_is_a_frame() {
        let (base, seen) = homepod("tok").await;
        post_event(
            &short_client(),
            &base,
            "tok",
            &ToHomepod::Chat { text: "yo".into() },
        )
        .await
        .unwrap();
        let (head, body) = seen.lock().unwrap().last().cloned().unwrap();
        assert!(head.starts_with("POST /api/link/event"));
        assert_eq!(body, r#"{"v":1,"msg":{"type":"chat","text":"yo"}}"#);
        let bad = post_event(
            &short_client(),
            &base,
            "nope",
            &ToHomepod::Chat { text: "x".into() },
        )
        .await;
        assert!(bad.unwrap_err().contains("401"));
    }

    #[tokio::test]
    async fn stream_lines_are_forwarded() {
        let (base, _) = serve(|head, _| {
            if head.starts_with("GET /api/link/stream") {
                (200, "{\"v\":1,\"msg\":{\"type\":\"ping\"}}\n{\"v\":1,\"msg\":{\"type\":\"chat\",\"text\":\"a\"}}\n".into())
            } else {
                (404, String::new())
            }
        })
        .await;
        let mut got = Vec::new();
        let r = read_stream(&stream_client(), &base, "t", |l| got.push(l)).await;
        assert_eq!(r.unwrap_err(), "stream closed");
        let msgs: Vec<ToPc> = got
            .iter()
            .map(|l| dexa_link::decode_line::<ToPc>(l).unwrap().msg)
            .collect();
        assert_eq!(msgs, vec![ToPc::Ping, ToPc::Chat { text: "a".into() }]);
    }

    #[test]
    fn line_buffer_handles_split_chunks_and_blank_lines() {
        let mut b = LineBuffer::default();
        assert!(b.push(b"ab").unwrap().is_empty());
        assert_eq!(b.push(b"c\n\n\nde").unwrap(), vec!["abc"]);
        assert_eq!(b.push(b"f\n").unwrap(), vec!["def"]);
    }

    #[test]
    fn url_join() {
        assert_eq!(url("http://a:1/", "/x"), "http://a:1/x");
    }
}
