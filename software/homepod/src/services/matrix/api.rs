//! Thin Matrix client-server HTTP API client.

use super::*;

pub(super) fn enc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}

pub(super) fn is_loopback_http(s: &str) -> bool {
    ["http://127.0.0.1", "http://localhost", "http://[::1]"]
        .iter()
        .any(|p| {
            s.strip_prefix(p)
                .is_some_and(|r| r.is_empty() || r.starts_with(':') || r.starts_with('/'))
        })
}

/// The homeserver address checked: https only (plain http only for loopback).
pub fn clean_homeserver(s: &str) -> Option<String> {
    let s = s.trim().trim_end_matches('/');
    (s.starts_with("https://") || is_loopback_http(s)).then(|| s.to_owned())
}

pub(super) struct Api {
    http: reqwest::Client,
    base: String,
    token: String,
    txn: AtomicU64,
}

impl Api {
    pub(super) fn new(base: String, token: String) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_millis(SYNC_TIMEOUT_MS + 20_000))
            .build()
            .unwrap_or_default();
        Self {
            http,
            base,
            token,
            txn: AtomicU64::new(0),
        }
    }

    fn txn_id(&self) -> String {
        format!(
            "dexa{}-{}",
            chrono::Utc::now().timestamp_millis(),
            self.txn.fetch_add(1, Ordering::Relaxed)
        )
    }

    async fn call(&self, req: reqwest::RequestBuilder) -> Result<Value> {
        let resp = req
            .bearer_auth(&self.token)
            .send()
            .await
            .context("homeserver request")?;
        let status = resp.status();
        let body: Value = resp.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            let code = body["errcode"].as_str().unwrap_or("");
            anyhow::bail!("homeserver answered HTTP {status} {code}");
        }
        Ok(body)
    }

    /// A file of the media repository (`mxc://server/id`), at most `max` bytes.
    pub(super) async fn download(&self, mxc: &str, max: usize) -> Result<Vec<u8>> {
        let rest = mxc.strip_prefix("mxc://").context("not an mxc address")?;
        let (server, id) = rest.split_once('/').context("not an mxc address")?;
        anyhow::ensure!(
            !id.contains('/') && !server.is_empty() && !id.is_empty(),
            "not an mxc address"
        );
        let mut last = anyhow::anyhow!("no answer");
        for path in [
            "_matrix/client/v1/media/download",
            "_matrix/media/v3/download",
        ] {
            let url = format!("{}/{path}/{}/{}", self.base, enc(server), enc(id));
            match self.http.get(url).bearer_auth(&self.token).send().await {
                Ok(r) if r.status().is_success() => {
                    anyhow::ensure!(
                        r.content_length().is_none_or(|l| l as usize <= max),
                        "the file is too large"
                    );
                    let bytes = r.bytes().await?;
                    anyhow::ensure!(bytes.len() <= max, "the file is too large");
                    return Ok(bytes.to_vec());
                }
                Ok(r) => last = anyhow::anyhow!("homeserver answered HTTP {}", r.status()),
                Err(e) => last = e.into(),
            }
        }
        Err(last)
    }

    pub(super) async fn whoami(&self) -> Result<String> {
        let v = self
            .call(
                self.http
                    .get(format!("{}/_matrix/client/v3/account/whoami", self.base)),
            )
            .await?;
        v["user_id"]
            .as_str()
            .map(str::to_owned)
            .context("whoami has no user_id")
    }

    pub(super) async fn sync(&self, since: Option<&str>, timeout_ms: u64) -> Result<Value> {
        let filter = json!({"presence": {"types": []}, "account_data": {"types": []}, "room": {"ephemeral": {"types": []}, "account_data": {"types": []}, "timeline": {"limit": 30}}}).to_string();
        let mut url = format!(
            "{}/_matrix/client/v3/sync?timeout={timeout_ms}&filter={}",
            self.base,
            enc(&filter)
        );
        if let Some(s) = since {
            url.push_str(&format!("&since={}", enc(s)));
        }
        self.call(self.http.get(url)).await
    }

    pub(super) async fn send_event(&self, room: &str, kind: &str, content: Value) -> Result<()> {
        let url = format!(
            "{}/_matrix/client/v3/rooms/{}/send/{}/{}",
            self.base,
            enc(room),
            enc(kind),
            self.txn_id()
        );
        self.call(self.http.put(url).json(&content))
            .await
            .map(|_| ())
    }

    pub(super) async fn send_text(&self, room: &str, text: &str) -> Result<()> {
        let text: String = text.chars().take(MAX_REPLY_CHARS).collect();
        self.send_event(
            room,
            "m.room.message",
            json!({"msgtype": "m.text", "body": text}),
        )
        .await
    }

    pub(super) async fn redact(&self, room: &str, event_id: &str) -> Result<()> {
        let url = format!(
            "{}/_matrix/client/v3/rooms/{}/redact/{}/{}",
            self.base,
            enc(room),
            enc(event_id),
            self.txn_id()
        );
        self.call(
            self.http
                .put(url)
                .json(&json!({"reason": "command password"})),
        )
        .await
        .map(|_| ())
    }

    /// The homeserver's TURN/STUN URIs. Only the URIs are kept: the username and password are never read.
    pub(super) async fn turn_uris(&self) -> Result<Vec<String>> {
        let v = self
            .call(
                self.http
                    .get(format!("{}/_matrix/client/v3/voip/turnServer", self.base)),
            )
            .await?;
        Ok(v["uris"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|u| u.as_str().map(str::to_owned))
            .collect())
    }

    pub(super) async fn join(&self, room: &str) -> Result<()> {
        self.call(
            self.http
                .post(format!(
                    "{}/_matrix/client/v3/join/{}",
                    self.base,
                    enc(room)
                ))
                .json(&json!({})),
        )
        .await
        .map(|_| ())
    }
}
