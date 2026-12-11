//! The panel's HTTP plumbing: request parsing and the response helpers shared by every `web_*` route module.

use std::collections::HashMap;

use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Largest request body the panel accepts (6 MB, for wallpaper uploads).
const MAX_BODY_BYTES: usize = 6 * 1024 * 1024;

pub(in crate::services) struct Request {
    pub method: String,
    pub path: String,
    pub query: HashMap<String, String>,
    pub body: Vec<u8>,
    /// Header names in lower case.
    pub headers: HashMap<String, String>,
}

impl Request {
    /// A query parameter, or "" when it is missing.
    pub fn param(&self, key: &str) -> &str {
        self.query.get(key).map(String::as_str).unwrap_or("")
    }

    /// A request header by lower-case name.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }
}

pub(super) async fn read_request(stream: &mut TcpStream) -> anyhow::Result<Option<Request>> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 8192];

    let header_end = loop {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Ok(None);
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > 64 * 1024 {
            return Ok(None);
        }
    };

    let head_str = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head_str.lines();
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_owned();
    let raw_path = parts.next().unwrap_or("/");
    let (path, query_str) = raw_path.split_once('?').unwrap_or((raw_path, ""));
    let query = url::form_urlencoded::parse(query_str.as_bytes())
        .into_owned()
        .collect();

    let mut content_len: usize = 0;
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_len = v.trim().parse().unwrap_or(0);
            }
        }
    }
    if content_len > MAX_BODY_BYTES {
        respond_json(
            stream,
            "413 Payload Too Large",
            &json!({"error": "File is too large (max 6 MB)"}),
        )
        .await?;
        return Ok(None);
    }

    let mut body = buf[header_end..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_len);

    Ok(Some(Request {
        method,
        path: path.to_owned(),
        query,
        body,
        headers,
    }))
}

pub(in crate::services) async fn respond(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> anyhow::Result<()> {
    respond_with(stream, status, content_type, "no-store", body).await
}

pub(in crate::services) async fn respond_with(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    cache: &str,
    body: &[u8],
) -> anyhow::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: {cache}\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await?;
    Ok(())
}

pub(in crate::services) async fn respond_json(
    stream: &mut TcpStream,
    status: &str,
    value: &serde_json::Value,
) -> anyhow::Result<()> {
    respond(
        stream,
        status,
        "application/json",
        value.to_string().as_bytes(),
    )
    .await
}

pub(in crate::services) async fn bad_request(
    stream: &mut TcpStream,
    msg: &str,
) -> anyhow::Result<()> {
    respond_json(stream, "400 Bad Request", &json!({"error": msg})).await
}

pub(in crate::services) async fn ok(stream: &mut TcpStream) -> anyhow::Result<()> {
    respond_json(stream, "200 OK", &json!({"ok": true})).await
}
