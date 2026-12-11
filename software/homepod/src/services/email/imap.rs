//! Reading mail over IMAP: sessions, header and body parsing, RFC 2047 decoding.

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailSummary {
    pub uid: u64,
    pub date: String,
    pub from: String,
    pub subject: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailMessage {
    pub uid: u64,
    pub headers: String,
    pub body: String,
}

pub(super) struct ImapSession {
    reader: BufReader<tokio::io::ReadHalf<TlsStream<TcpStream>>>,
    writer: tokio::io::WriteHalf<TlsStream<TcpStream>>,
    tag_seq: u32,
}

/// A TLS connection to a mail server (IMAP 993, SMTP 465), certificate checked against the web roots.
/// A TLS client config with the web's root certificates. The crypto provider is named on purpose: both `ring` (reqwest)
/// and `aws-lc-rs` (tokio-rustls) are built in, and `ClientConfig::builder()` panics when it has to guess between them.
#[allow(deprecated)] // `ring::default_provider` is deprecated only in favour of post-quantum providers; ring is the one built in
pub(crate) fn tls_client_config() -> tokio_rustls::rustls::ClientConfig {
    let mut root_store = tokio_rustls::rustls::RootCertStore::empty();
    root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    tokio_rustls::rustls::ClientConfig::builder_with_provider(Arc::new(
        tokio_rustls::rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("ring supports the default TLS versions")
    .with_root_certificates(root_store)
    .with_no_client_auth()
}

pub(super) async fn tls_connect(host: &str, port: u16) -> Result<TlsStream<TcpStream>> {
    let tls_cfg = tls_client_config();
    let connector = TlsConnector::from(Arc::new(tls_cfg));
    let server_name = rustls_pki_types::ServerName::try_from(host.to_string())
        .map_err(|_| anyhow::anyhow!("Invalid mail host '{host}'"))?;

    let tcp = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        TcpStream::connect((host, port)),
    )
    .await
    .context("Mail server TCP connect timed out")?
    .with_context(|| format!("Connect to mail server {host}:{port}"))?;

    let tls = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        connector.connect(server_name, tcp),
    )
    .await
    .context("Mail server TLS handshake timed out")??;
    Ok(tls)
}

impl ImapSession {
    pub(super) async fn connect(host: &str, port: u16) -> Result<Self> {
        let tls = tls_connect(host, port).await?;
        let (r, writer) = tokio::io::split(tls);
        let mut session = Self {
            reader: BufReader::new(r),
            writer,
            tag_seq: 0,
        };
        let mut greeting = String::new();
        session.reader.read_line(&mut greeting).await?;
        if !greeting.starts_with("* OK") && !greeting.starts_with("* PREAUTH") {
            anyhow::bail!("Unexpected IMAP greeting: {}", greeting.trim());
        }
        Ok(session)
    }

    pub(super) async fn command(&mut self, cmd: &str) -> Result<Vec<Vec<u8>>> {
        self.tag_seq += 1;
        let tag = format!("A{:04}", self.tag_seq);
        let wire = format!("{tag} {cmd}\r\n");
        self.writer.write_all(wire.as_bytes()).await?;
        self.writer.flush().await?;

        let mut chunks: Vec<Vec<u8>> = Vec::new();
        loop {
            let mut line = Vec::new();
            let n = tokio::time::timeout(
                std::time::Duration::from_secs(15),
                self.reader.read_until(b'\n', &mut line),
            )
            .await
            .context("IMAP read timed out")??;
            if n == 0 {
                anyhow::bail!("IMAP connection closed unexpectedly");
            }
            let text = String::from_utf8_lossy(&line);
            if text.starts_with(&tag) {
                let rest = text[tag.len()..].trim();
                if rest.starts_with("OK") {
                    break;
                }
                anyhow::bail!("IMAP command failed: {}", text.trim());
            }
            // Check for trailing literal `{N}\r\n`
            let trimmed = text.trim_end_matches(&['\r', '\n'][..]);
            chunks.push(line.clone());
            if let Some(lit_len) = parse_literal_len(trimmed) {
                let mut lit = vec![0u8; lit_len];
                self.reader.read_exact(&mut lit).await?;
                chunks.push(lit);
            }
        }
        Ok(chunks)
    }

    pub(super) async fn logout(mut self) {
        let _ = self.command("LOGOUT").await;
    }
}

pub(super) fn parse_literal_len(line: &str) -> Option<usize> {
    let trimmed = line.strip_suffix('}')?;
    let (_, num) = trimmed.rsplit_once('{')?;
    num.parse::<usize>().ok().filter(|&n| n <= 8 * 1024 * 1024)
}

pub(super) fn quote_imap(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

pub(super) fn load_credentials(config: &Config) -> Result<(EmailConfig, String)> {
    let cfg: EmailConfig = config.section("email");
    anyhow::ensure!(
        !cfg.host.trim().is_empty(),
        "[email] host is not configured"
    );
    anyhow::ensure!(
        !cfg.username.trim().is_empty(),
        "[email] username is not configured"
    );
    let pass = config
        .secret("IMAP_PASSWORD")
        .filter(|p| !p.is_empty())
        .ok_or_else(|| anyhow::anyhow!("IMAP_PASSWORD is missing from secrets.toml or env"))?;
    Ok((cfg, pass))
}

pub async fn list_recent(config: &Config, limit: usize) -> Result<Vec<EmailSummary>> {
    let (cfg, pass) = load_credentials(config)?;
    let limit = limit.clamp(1, 25);
    let mut imap = ImapSession::connect(cfg.host.trim(), cfg.port).await?;
    imap.command(&format!(
        "LOGIN {} {}",
        quote_imap(&cfg.username),
        quote_imap(&pass)
    ))
    .await?;
    imap.command(&format!("EXAMINE {}", quote_imap(&cfg.mailbox)))
        .await?;

    let search_chunks = imap.command("UID SEARCH ALL").await?;
    let mut uids: Vec<u64> = Vec::new();
    for chunk in &search_chunks {
        let s = String::from_utf8_lossy(chunk);
        if let Some(rest) = s.trim().strip_prefix("* SEARCH") {
            for tok in rest.split_whitespace() {
                if let Ok(u) = tok.parse::<u64>() {
                    uids.push(u);
                }
            }
        }
    }
    if uids.is_empty() {
        imap.logout().await;
        return Ok(Vec::new());
    }
    let recent: Vec<String> = uids.iter().rev().take(limit).map(u64::to_string).collect();
    let uid_set = recent.join(",");
    let fetch_chunks = imap
        .command(&format!(
            "UID FETCH {uid_set} (UID BODY.PEEK[HEADER.FIELDS (FROM SUBJECT DATE)])"
        ))
        .await?;
    imap.logout().await;

    let mut summaries = parse_fetch_headers(&fetch_chunks);
    summaries.sort_by_key(|m| std::cmp::Reverse(m.uid));
    Ok(summaries)
}

pub async fn read_message(config: &Config, uid: u64) -> Result<EmailMessage> {
    let (cfg, pass) = load_credentials(config)?;
    let mut imap = ImapSession::connect(cfg.host.trim(), cfg.port).await?;
    imap.command(&format!(
        "LOGIN {} {}",
        quote_imap(&cfg.username),
        quote_imap(&pass)
    ))
    .await?;
    imap.command(&format!("EXAMINE {}", quote_imap(&cfg.mailbox)))
        .await?;

    let chunks = imap
        .command(&format!(
            "UID FETCH {uid} (BODY.PEEK[HEADER.FIELDS (FROM TO SUBJECT DATE)] BODY.PEEK[TEXT])"
        ))
        .await?;
    imap.logout().await;

    Ok(parse_message_chunks(uid, &chunks))
}

pub fn parse_fetch_headers(chunks: &[Vec<u8>]) -> Vec<EmailSummary> {
    let mut out = Vec::new();
    let mut current_uid: Option<u64> = None;
    let mut expect_header_lit = false;

    for chunk in chunks {
        let s = String::from_utf8_lossy(chunk);
        if expect_header_lit {
            expect_header_lit = false;
            if let Some(uid) = current_uid {
                let (from, subject, date) = parse_header_block(&s);
                out.push(EmailSummary {
                    uid,
                    date,
                    from,
                    subject,
                });
            }
            continue;
        }
        if let Some(uid) = extract_uid(&s) {
            current_uid = Some(uid);
        }
        if s.contains("BODY[HEADER.FIELDS")
            && parse_literal_len(s.trim_end_matches(&['\r', '\n'][..])).is_some()
        {
            expect_header_lit = true;
        }
    }
    out
}

pub fn parse_message_chunks(uid: u64, chunks: &[Vec<u8>]) -> EmailMessage {
    let mut headers = String::new();
    let mut body = String::new();
    let mut next_kind: u8 = 0; // 1 = header, 2 = text

    for chunk in chunks {
        let s = String::from_utf8_lossy(chunk);
        match next_kind {
            1 => {
                headers = decode_rfc2047_in_headers(&s);
                next_kind = 0;
                continue;
            }
            2 => {
                body = clean_body(&s);
                next_kind = 0;
                continue;
            }
            _ => {}
        }
        let trimmed = s.trim_end_matches(&['\r', '\n'][..]);
        if parse_literal_len(trimmed).is_some() {
            if s.contains("HEADER.FIELDS") {
                next_kind = 1;
            } else if s.contains("BODY[TEXT]") {
                next_kind = 2;
            }
        }
    }
    EmailMessage {
        uid,
        headers,
        body: truncate_chars(&body, MAX_BODY_CHARS),
    }
}

pub(super) fn extract_uid(line: &str) -> Option<u64> {
    let idx = line.find("UID ")?;
    let rest = &line[idx + 4..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

pub(super) fn parse_header_block(raw: &str) -> (String, String, String) {
    let unfolded = raw
        .replace("\r\n ", " ")
        .replace("\r\n\t", " ")
        .replace("\n ", " ");
    let mut from = String::new();
    let mut subject = String::new();
    let mut date = String::new();
    for line in unfolded.lines() {
        if let Some((k, v)) = line.split_once(':') {
            let val = decode_rfc2047(v.trim());
            match k.trim().to_ascii_lowercase().as_str() {
                "from" => from = val,
                "subject" => subject = val,
                "date" => date = val,
                _ => {}
            }
        }
    }
    (
        from,
        if subject.is_empty() {
            "(no subject)".into()
        } else {
            subject
        },
        date,
    )
}

pub(super) fn decode_rfc2047_in_headers(raw: &str) -> String {
    raw.lines()
        .map(decode_rfc2047)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Decode RFC 2047 `=?charset?B|Q?payload?=` tokens.
pub fn decode_rfc2047(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("=?") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(q1) = after.find('?') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let after_charset = &after[q1 + 1..];
        let Some(q2) = after_charset.find('?') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let encoding = &after_charset[..q2];
        let payload_start = &after_charset[q2 + 1..];
        let Some(end) = payload_start.find("?=") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let payload = &payload_start[..end];
        let decoded = match encoding.to_ascii_uppercase().as_str() {
            "B" => base64::engine::general_purpose::STANDARD
                .decode(payload.as_bytes())
                .ok()
                .and_then(|b| String::from_utf8(b).ok()),
            "Q" => Some(decode_q_word(payload)),
            _ => None,
        };
        match decoded {
            Some(d) => out.push_str(&d),
            None => out.push_str(&rest[start..start + 2 + q1 + 1 + q2 + 1 + end + 2]),
        }
        rest = &payload_start[end + 2..];
    }
    out.push_str(rest);
    out
}

pub(super) fn decode_q_word(s: &str) -> String {
    let mut bytes = Vec::with_capacity(s.len());
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'_' {
            bytes.push(b' ');
            i += 1;
        } else if b[i] == b'=' && i + 2 < b.len() {
            if let Ok(hex) = std::str::from_utf8(&b[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    bytes.push(v);
                    i += 3;
                    continue;
                }
            }
            bytes.push(b[i]);
            i += 1;
        } else {
            bytes.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

pub(super) fn clean_body(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.contains("<html") || trimmed.contains("<div") || trimmed.contains("<p>") {
        crate::services::recipe::strip_html(trimmed)
    } else {
        trimmed.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut iter = s.char_indices();
    if let Some((byte_idx, _)) = iter.nth(max_chars) {
        format!("{}…", &s[..byte_idx])
    } else {
        s.to_string()
    }
}
