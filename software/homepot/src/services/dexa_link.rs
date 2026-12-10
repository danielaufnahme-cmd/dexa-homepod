//! Client for PC Dexa (`[dexa_link] pc_url`, `DEXA_LINK_TOKEN` in secrets.toml).

use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::bus::Track;
use crate::config::Config;

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct DexaLinkConfig {
    pub pc_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PcPlaylist {
    pub name: String,
    #[serde(default)]
    pub track_count: usize,
}

pub struct DexaLinkClient {
    pc_url: String,
    token: Option<String>,
    http: reqwest::Client,
}

impl DexaLinkClient {
    pub fn from_config(config: &Config) -> Self {
        let cfg: DexaLinkConfig = config.section("dexa_link");
        let token = config.secret("DEXA_LINK_TOKEN");
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        Self {
            pc_url: cfg.pc_url.trim().trim_end_matches('/').to_string(),
            token,
            http,
        }
    }

    pub fn is_configured(&self) -> bool {
        !self.pc_url.is_empty()
    }

    fn require_url(&self) -> Result<&str> {
        if self.pc_url.is_empty() {
            anyhow::bail!(
                "PC Dexa link is not configured (set [dexa_link] pc_url in config.toml)."
            );
        }
        Ok(&self.pc_url)
    }

    fn auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.token {
            Some(tok) if !tok.is_empty() => req.bearer_auth(tok),
            _ => req,
        }
    }

    fn map_reach_err(err: reqwest::Error) -> anyhow::Error {
        if err.is_connect() || err.is_timeout() {
            anyhow::anyhow!("PC Dexa is unreachable right now (check that your PC is awake and pc_url is correct).")
        } else {
            anyhow::anyhow!("PC Dexa request failed: {err}")
        }
    }

    pub async fn open_email(&self, query: Option<&str>) -> Result<String> {
        let base = self.require_url()?;
        let body = serde_json::json!({
            "action": "open_email",
            "query": query.unwrap_or(""),
        });
        let resp = self
            .auth(
                self.http
                    .post(format!("{base}/api/homepot/action"))
                    .json(&body),
            )
            .send()
            .await
            .map_err(Self::map_reach_err)?;
        if !resp.status().is_success() {
            anyhow::bail!("PC Dexa returned HTTP {} for open_email", resp.status());
        }
        let v: serde_json::Value = resp.json().await.unwrap_or_default();
        Ok(v.get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("Opened email on your PC.")
            .to_string())
    }

    pub async fn play_on_pc(&self, query: &str, track: Option<&Track>) -> Result<String> {
        let base = self.require_url()?;
        let body = serde_json::json!({
            "action": "play_on_pc",
            "query": query,
            "track": track,
        });
        let resp = self
            .auth(
                self.http
                    .post(format!("{base}/api/homepot/action"))
                    .json(&body),
            )
            .send()
            .await
            .map_err(Self::map_reach_err)?;
        if !resp.status().is_success() {
            anyhow::bail!("PC Dexa returned HTTP {} for play_on_pc", resp.status());
        }
        let v: serde_json::Value = resp.json().await.unwrap_or_default();
        Ok(v.get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("Started playback on your PC.")
            .to_string())
    }

    pub async fn send_text(&self, kind: &str, title: &str, text: &str) -> Result<String> {
        let base = self.require_url()?;
        let body = serde_json::json!({
            "action": kind,
            "title": title,
            "text": text,
        });
        let resp = self
            .auth(
                self.http
                    .post(format!("{base}/api/homepot/action"))
                    .json(&body),
            )
            .send()
            .await
            .map_err(Self::map_reach_err)?;
        if !resp.status().is_success() {
            anyhow::bail!("PC Dexa returned HTTP {} for {kind}", resp.status());
        }
        let v: serde_json::Value = resp.json().await.unwrap_or_default();
        Ok(v.get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("Sent to your PC.")
            .to_string())
    }

    pub async fn list_playlists(&self) -> Result<Vec<PcPlaylist>> {
        let base = self.require_url()?;
        let resp = self
            .auth(self.http.get(format!("{base}/api/homepot/playlists")))
            .send()
            .await
            .map_err(Self::map_reach_err)?;
        if !resp.status().is_success() {
            anyhow::bail!("PC Dexa returned HTTP {} for list_playlists", resp.status());
        }
        let v: serde_json::Value = resp.json().await.context("parse PC playlists JSON")?;
        if let Some(arr) = v
            .get("playlists")
            .or_else(|| v.as_array().map(|_| &v))
            .and_then(|x| x.as_array())
        {
            let mut out = Vec::new();
            for item in arr {
                if let Some(name) = item.as_str() {
                    out.push(PcPlaylist {
                        name: name.to_string(),
                        track_count: 0,
                    });
                } else if let Ok(pl) = serde_json::from_value::<PcPlaylist>(item.clone()) {
                    out.push(pl);
                }
            }
            return Ok(out);
        }
        Ok(Vec::new())
    }
}
