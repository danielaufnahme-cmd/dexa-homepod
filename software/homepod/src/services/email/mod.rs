//! IMAP over TLS client using `tokio-rustls` + `webpki-roots`.
//!
//! Read-only (`list_recent`, `read_message`): the parcel tracker looks at shipping emails with it.
//! Reading mail aloud, the inbox triage and SMTP replies were removed (delete/removed-r5/REMOVED.md).
//! Everything that comes out of an email is untrusted data.

use std::sync::Arc;

use anyhow::{Context, Result};
use base64::Engine;
use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_rustls::TlsConnector;

use crate::config::Config;

mod imap;

pub use self::imap::*;

const MAX_BODY_CHARS: usize = 4000;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct EmailConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub mailbox: String,
}

impl Default for EmailConfig {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 993,
            username: String::new(),
            mailbox: "INBOX".to_string(),
        }
    }
}

/// Email text handed to the assistant is fenced, and nothing inside can close the fence.
pub fn fence_untrusted(text: &str) -> String {
    text.replace("<<", "< <")
        .replace(">>", "> >")
        .replace("UNTRUSTED_EMAIL", "untrusted_email")
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tls_tests {
    #[test]
    fn the_tls_config_builds_without_a_default_crypto_provider() {
        // Used to panic with "Could not automatically determine the process-level CryptoProvider".
        let _ = super::tls_client_config();
    }
}
