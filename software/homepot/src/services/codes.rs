//! 2FA / login code catcher.
//!
//! Polls the unread mail (read-only, the same IMAP path as the inbox tools) for verification codes and shows
//! the newest one big on the screen for 60 seconds. Each tap on "+30 s" adds 30 s to the time that is LEFT.
//!
//! Safety: mail is untrusted. Only the digits and a sanitised sender name leave this module; no text from a
//! mail is ever treated as an instruction. A code is kept in memory only: it is never logged, never written to
//! disk, never sent to ntfy or Matrix and not even returned by the web panel (which shows only that one is active).
//!
//! Config `[codes]`: `enabled` (true), `poll_secs` (30, 10..=600), `show_secs` (60).

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;

use crate::bus::{Bus, Command, Event};
use crate::services::ServiceState;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct CodesConfig {
    pub enabled: bool,
    pub poll_secs: u64,
    pub show_secs: u64,
}

impl Default for CodesConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            poll_secs: 30,
            show_secs: 60,
        }
    }
}

/// How much time a tap on "+30 s" adds, and the most time that can be on the clock.
pub const EXTEND_MS: u64 = 30_000;
pub const MAX_REMAINING_MS: u64 = 10 * 60_000;
/// Mails older than this are not "just arrived": their codes are stale.
const MAX_MAIL_AGE_S: i64 = 10 * 60;

// ------------------------------------------------------------------ countdown

/// The time a code stays on the screen. Pure: every method takes "now" (Unix ms).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Countdown {
    expires_ms: u64,
}

impl Countdown {
    pub fn new(now_ms: u64, secs: u64) -> Self {
        Self {
            expires_ms: now_ms + secs * 1000,
        }
    }

    pub fn expires_at_ms(&self) -> u64 {
        self.expires_ms
    }

    /// Milliseconds left (0 once over).
    pub fn remaining(&self, now_ms: u64) -> u64 {
        self.expires_ms.saturating_sub(now_ms)
    }

    pub fn expired(&self, now_ms: u64) -> bool {
        self.remaining(now_ms) == 0
    }

    /// +30 s on the REMAINING time (never more than ten minutes on the clock). Too late once it ran out.
    pub fn extend(&mut self, now_ms: u64) -> bool {
        let left = self.remaining(now_ms);
        if left == 0 {
            return false;
        }
        self.expires_ms = now_ms + (left + EXTEND_MS).min(MAX_REMAINING_MS);
        true
    }
}

// ------------------------------------------------------------------ finding the code

const KEYWORDS: &[&str] = &[
    "verification",
    "verify",
    "verifikační",
    "verifikace",
    "verifizierung",
    "bestätigungscode",
    "bestätigung",
    "sicherheitscode",
    "einmalcode",
    "einmal",
    "einmalig",
    "otp",
    "passcode",
    "one-time",
    "one time",
    "security code",
    "login code",
    "log in code",
    "sign in code",
    "sign-in code",
    "confirmation code",
    "access code",
    "authentication",
    "authenticat",
    "2fa",
    "two-factor",
    "código",
    "codigo",
    "verificación",
    "verificacion",
    "kód",
    "kod ",
    "kodem",
    "code",
    " pin",
    "ověřovací",
    "přihlašovací",
    "code de",
    "vérification",
    "codice",
    "kode",
    "your code",
];

/// Words right before a number that make it an order, phone, reference or similar number, not a code.
const NOT_CODE_BEFORE: &[&str] = &[
    "order",
    "invoice",
    "tracking",
    "reference",
    "ref.",
    "ref:",
    "phone",
    "tel.",
    "tel:",
    "call ",
    "fax",
    "bestell",
    "objedn",
    "pedido",
    "factura",
    "faktura",
    "rechnung",
    "ticket",
    "booking",
    "iban",
    "zip",
    "postal",
    "postcode",
    "psč",
    "amount",
    "total",
    "price",
    "balance",
    "sku",
    "parcel",
    "shipment",
];

/// Keywords too common to rescue a number that is named as something else ("zip code 12345").
const WEAK_KEYWORDS: &[&str] = &["code", " pin", "kod ", "kode", "your code", "codice", "kód"];

const CURRENCY_AFTER: &[&str] = &[
    "eur", "usd", "gbp", "czk", "kč", "kc", "dollar", "euro", "€", "$", "£", "%", "chf", "pln",
    "zł", "usd.", "€.",
];

fn is_alnum(c: char) -> bool {
    c.is_alphanumeric()
}

fn lower_chars(s: &str) -> Vec<char> {
    s.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

fn find_sub(hay: &[char], needle: &str, from: usize, to: usize) -> Option<usize> {
    let n: Vec<char> = needle.chars().collect();
    let to = to.min(hay.len());
    if n.is_empty() || to < from + n.len() {
        return None;
    }
    (from..=to - n.len()).find(|&i| hay[i..i + n.len()] == n[..])
}

#[derive(Debug)]
struct Candidate {
    digits: String,
    start: usize,
    end: usize,
}

fn digit_run(chars: &[char], from: usize) -> usize {
    let mut e = from;
    while e < chars.len() && chars[e].is_ascii_digit() {
        e += 1;
    }
    e
}

fn candidates(chars: &[char]) -> Vec<Candidate> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() || (i > 0 && (is_alnum(chars[i - 1]) || chars[i - 1] == '_'))
        {
            // skip the whole alphanumeric word so that "abc123456" is not read as a code
            if chars[i].is_ascii_digit() {
                i = digit_run(chars, i);
            } else {
                i += 1;
            }
            continue;
        }
        let e1 = digit_run(chars, i);
        let len1 = e1 - i;
        let mut digits: String = chars[i..e1].iter().collect();
        let mut end = e1;
        // "123-456" and "123 456"
        if len1 <= 4
            && e1 + 1 < chars.len()
            && (chars[e1] == '-' || (chars[e1] == ' ' && len1 >= 3))
            && chars[e1 + 1].is_ascii_digit()
        {
            let e2 = digit_run(chars, e1 + 1);
            let len2 = e2 - (e1 + 1);
            let sep_ok = if chars[e1] == '-' {
                (2..=4).contains(&len1) && (2..=4).contains(&len2)
            } else {
                len1 == len2 && (len1 == 3 || len1 == 4)
            };
            let followed_by_more = e2 < chars.len()
                && (chars[e2] == '-' || is_alnum(chars[e2]))
                && !(chars[e2] == '-' && !(e2 + 1 < chars.len() && chars[e2 + 1].is_ascii_digit()));
            if sep_ok && !followed_by_more && (4..=8).contains(&(len1 + len2)) {
                digits.extend(chars[e1 + 1..e2].iter());
                end = e2;
            }
        }
        let n = digits.len();
        let after = chars.get(end).copied();
        let mut ok = (4..=8).contains(&n) && !after.is_some_and(|c| is_alnum(c) || c == '_');
        // a dash or dot glued to more digits is a phone number, date or amount
        if let Some(c) = after {
            if (c == '-' || c == '.' || c == ',' || c == '/' || c == ':')
                && chars.get(end + 1).is_some_and(|d| d.is_ascii_digit())
            {
                ok = false;
            }
        }
        if i > 0 {
            let prev = chars[i - 1];
            if matches!(prev, '+' | '#' | '$' | '€' | '£' | '(' | '/' | '@') {
                ok = false;
            }
            if (prev == '.' || prev == ',' || prev == '-' || prev == ':')
                && i > 1
                && chars[i - 2].is_ascii_digit()
            {
                ok = false;
            }
        }
        if ok {
            out.push(Candidate {
                digits,
                start: i,
                end,
            });
        }
        i = end.max(e1);
    }
    out
}

/// The login code in a mail, if there is one: digits only (4 to 8), found near a word like "code", "verification",
/// "OTP", "einmal" or "kód". Years, amounts, phone numbers and order numbers are ignored.
pub fn extract_code(subject: &str, body: &str) -> Option<String> {
    let text = format!("{subject} . {body}");
    let chars: Vec<char> = text.chars().collect();
    let low = lower_chars(&text);
    let mut best: Option<(u32, Candidate)> = None;
    for c in candidates(&chars) {
        let n = c.digits.len();
        // before-window, after-window
        let before_from = c.start.saturating_sub(60);
        let after_to = (c.end + 40).min(low.len());
        // numbers that are named as something else
        let near_before_from = c.start.saturating_sub(18);
        if NOT_CODE_BEFORE
            .iter()
            .any(|w| find_sub(&low, w, near_before_from, c.start).is_some())
            && !KEYWORDS
                .iter()
                .filter(|k| !WEAK_KEYWORDS.contains(k))
                .any(|k| find_sub(&low, k, near_before_from, c.start).is_some())
        {
            continue;
        }
        let tail: String = low[c.end..(c.end + 6).min(low.len())].iter().collect();
        let tail = tail.trim_start();
        if CURRENCY_AFTER.iter().any(|w| tail.starts_with(w)) {
            continue;
        }
        let mut score = 0u32;
        let adjacent = KEYWORDS
            .iter()
            .any(|k| find_sub(&low, k, c.start.saturating_sub(30), c.start).is_some());
        if adjacent {
            score = 3;
        } else if KEYWORDS
            .iter()
            .any(|k| find_sub(&low, k, before_from, c.start).is_some())
        {
            score = 2;
        } else if KEYWORDS
            .iter()
            .any(|k| find_sub(&low, k, c.end, after_to).is_some())
        {
            score = 1;
        }
        if score == 0 {
            continue;
        }
        // years are only a code when the keyword is right next to them
        let year = n == 4
            && c.digits
                .parse::<u32>()
                .is_ok_and(|y| (1900..=2100).contains(&y));
        let right_next_to_keyword = KEYWORDS
            .iter()
            .any(|k| find_sub(&low, k, c.start.saturating_sub(14), c.start).is_some());
        if year && !right_next_to_keyword {
            continue;
        }
        let rank = score * 10
            + if n == 6 {
                3
            } else if n == 4 || n == 8 {
                2
            } else {
                1
            };
        if best.as_ref().is_none_or(|(r, _)| rank > *r) {
            best = Some((rank, c));
        }
    }
    best.map(|(_, c)| c.digits)
}

/// A sender or service name that is safe to show: letters, digits and a few marks, at most 40 characters.
pub fn clean_name(raw: &str) -> String {
    let name = raw.split('<').next().unwrap_or(raw);
    let name = if name.trim().is_empty() {
        // only an address: use the part of the domain that names the service
        let addr = raw.trim().trim_matches(|c| c == '<' || c == '>');
        let domain = addr.rsplit('@').next().unwrap_or(addr);
        let parts: Vec<&str> = domain.split('.').collect();
        parts
            .get(parts.len().saturating_sub(2))
            .copied()
            .unwrap_or(domain)
            .to_owned()
    } else {
        name.trim().trim_matches('"').to_owned()
    };
    let kept: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '-' | '&' | '\'' | '_'))
        .collect();
    let kept = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    kept.chars().take(40).collect()
}

// ------------------------------------------------------------------ service

struct Active {
    code: String,
    sender: String,
    service: String,
    countdown: Countdown,
}

#[derive(Default)]
struct Inner {
    active: Option<Active>,
    seen: HashSet<u64>,
    last_error: String,
    last_poll_ms: u64,
}

pub struct CodeCatcher {
    bus: Bus,
    inner: Mutex<Inner>,
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl CodeCatcher {
    pub fn new(bus: Bus) -> Self {
        Self {
            bus,
            inner: Mutex::new(Inner::default()),
        }
    }

    /// Show `code` for `secs` seconds (a newer code replaces the older one).
    pub fn show(&self, code: &str, sender: &str, service: &str, secs: u64) {
        let countdown = Countdown::new(now_ms(), secs);
        let ev = Event::LoginCode {
            code: code.to_owned(),
            sender: sender.to_owned(),
            service: service.to_owned(),
            expires_at_ms: countdown.expires_at_ms(),
        };
        self.inner.lock().unwrap().active = Some(Active {
            code: code.to_owned(),
            sender: sender.to_owned(),
            service: service.to_owned(),
            countdown,
        });
        self.bus.emit(Event::WakeScreen);
        self.bus.emit(ev);
    }

    /// One tap on "+30 s". Returns false when nothing is on screen.
    pub fn extend(&self) -> bool {
        let now = now_ms();
        let ev = {
            let mut g = self.inner.lock().unwrap();
            let Some(a) = g.active.as_mut() else {
                return false;
            };
            if !a.countdown.extend(now) {
                return false;
            }
            Event::LoginCode {
                code: a.code.clone(),
                sender: a.sender.clone(),
                service: a.service.clone(),
                expires_at_ms: a.countdown.expires_at_ms(),
            }
        };
        self.bus.emit(ev);
        true
    }

    /// Clear an expired code (emits `LoginCodeCleared`). Returns true if one was cleared.
    pub fn tick(&self, now: u64) -> bool {
        let cleared = {
            let mut g = self.inner.lock().unwrap();
            if g.active.as_ref().is_some_and(|a| a.countdown.expired(now)) {
                g.active = None;
                true
            } else {
                false
            }
        };
        if cleared {
            self.bus.emit(Event::LoginCodeCleared);
        }
        cleared
    }

    pub fn emit_state(&self) {
        let ev = self
            .inner
            .lock()
            .unwrap()
            .active
            .as_ref()
            .map(|a| Event::LoginCode {
                code: a.code.clone(),
                sender: a.sender.clone(),
                service: a.service.clone(),
                expires_at_ms: a.countdown.expires_at_ms(),
            });
        if let Some(ev) = ev {
            self.bus.emit(ev);
        }
    }

    /// For the web panel: never contains the code itself.
    pub fn status_json(&self, cfg: &CodesConfig, mail_set_up: bool) -> serde_json::Value {
        let g = self.inner.lock().unwrap();
        let now = now_ms();
        serde_json::json!({
            "enabled": cfg.enabled,
            "mail_set_up": mail_set_up,
            "active": g.active.is_some(),
            "service": g.active.as_ref().map(|a| a.service.clone()),
            "sender": g.active.as_ref().map(|a| a.sender.clone()),
            "remaining_s": g.active.as_ref().map(|a| a.countdown.remaining(now) / 1000),
            "last_poll_s_ago": if g.last_poll_ms == 0 { None } else { Some(now.saturating_sub(g.last_poll_ms) / 1000) },
            "last_error": g.last_error,
        })
    }

    /// Look at the newest unread mails once.
    pub async fn poll(&self, st: &ServiceState, cfg: &CodesConfig) {
        let known = self.inner.lock().unwrap().seen.clone();
        let result = crate::services::email::unread_for_codes(&st.config, &known, 6).await;
        let mut found: Option<(String, String)> = None;
        {
            let mut g = self.inner.lock().unwrap();
            g.last_poll_ms = now_ms();
            match result {
                // The error text never contains mail content; it is the connection or login problem.
                Err(e) => g.last_error = e.to_string().chars().take(160).collect(),
                Ok((all, mails)) => {
                    g.last_error.clear();
                    g.seen.extend(all.iter().copied());
                    g.seen.retain(|u| all.contains(u));
                    for m in mails {
                        g.seen.insert(m.uid);
                        if found.is_none() && is_recent(&m.date, chrono::Utc::now()) {
                            if let Some(code) = extract_code(&m.subject, &m.body) {
                                found = Some((code, clean_name(&m.from)));
                            }
                        }
                    }
                }
            }
        }
        if let Some((code, sender)) = found {
            let service = if sender.is_empty() {
                "Login".to_owned()
            } else {
                sender.clone()
            };
            self.show(&code, &sender, &service, cfg.show_secs.clamp(10, 300));
        }
    }
}

/// A mail's `Date:` header is within the last ten minutes (an unreadable date counts as old).
pub fn is_recent(date_header: &str, now: chrono::DateTime<chrono::Utc>) -> bool {
    let Ok(d) = chrono::DateTime::parse_from_rfc2822(date_header.trim()) else {
        return false;
    };
    let age = now
        .signed_duration_since(d.with_timezone(&chrono::Utc))
        .num_seconds();
    (-120..=MAX_MAIL_AGE_S).contains(&age)
}

fn mail_set_up(st: &ServiceState) -> bool {
    let cfg: crate::services::email::EmailConfig = st.config.section("email");
    !cfg.host.trim().is_empty()
        && !cfg.username.trim().is_empty()
        && st.config.secret("IMAP_PASSWORD").is_some()
}

pub fn status(st: &ServiceState) -> serde_json::Value {
    let cfg: CodesConfig = st.config.section("codes");
    st.daily.codes.status_json(&cfg, mail_set_up(st))
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let cfg: CodesConfig = st.config.section("codes");
    // The "+30 s" button, and the one-second clock that clears an expired code.
    let mut rx = st.bus.subscribe_commands();
    let st2 = st.clone();
    rt.spawn(async move {
        while let Ok(cmd) = rx.recv().await {
            if cmd == Command::LoginCodeExtend {
                st2.daily.codes.extend();
            }
        }
    });
    let st3 = st.clone();
    rt.spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tick.tick().await;
            st3.daily.codes.tick(now_ms());
        }
    });
    if !cfg.enabled {
        return;
    }
    rt.spawn(async move {
        let every = cfg.poll_secs.clamp(10, 600);
        loop {
            tokio::time::sleep(Duration::from_secs(every)).await;
            if mail_set_up(&st) {
                st.daily.codes.poll(&st, &cfg).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_codes_in_many_forms() {
        let cases: &[(&str, &str, Option<&str>)] = &[
            (
                "Your verification code",
                "Your code is 482913. It expires in 10 minutes.",
                Some("482913"),
            ),
            (
                "Login",
                "Use 123-456 as your verification code",
                Some("123456"),
            ),
            ("", "Verification code: 7391", Some("7391")),
            ("", "Your OTP is 55321870 for the login", Some("55321870")),
            (
                "Ihr Einmalcode",
                "Ihr Einmalcode lautet 904417.",
                Some("904417"),
            ),
            ("", "Váš ověřovací kód je 665 120", Some("665120")),
            ("", "Tu código de verificación es 204518", Some("204518")),
            (
                "Security code",
                "123 456 is your security code",
                Some("123456"),
            ),
            // not codes
            ("", "Thanks for your order 482913 from 2024.", None),
            ("", "Your total is $482.91 for order #8841234", None),
            (
                "",
                "Call us on +34 600 123 456 or 600-123-456 about your account",
                None,
            ),
            ("", "The code of conduct changed in 2025.", None),
            (
                "",
                "Payment of 1,234.50 EUR received, verification pending",
                None,
            ),
            ("", "Your tracking number 1234567890 shipped", None),
            ("", "Meet us at 12:30 on 2026-12-09", None),
        ];
        for (subject, body, want) in cases {
            assert_eq!(
                extract_code(subject, body).as_deref(),
                *want,
                "{subject:?} / {body:?}"
            );
        }
        // the year is a code when the keyword is next to it
        assert_eq!(
            extract_code("", "Your code is 2025").as_deref(),
            Some("2025")
        );
        // a longer message: the code next to the keyword wins over a number far away
        assert_eq!(
            extract_code(
                "",
                "Hello! Invoice 99887766 attached. Your verification code is 112233."
            )
            .as_deref(),
            Some("112233")
        );
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("GitHub <noreply@github.com>"), "GitHub");
        assert_eq!(clean_name("\"Bank <script>\" <a@b.c>"), "Bank");
        assert_eq!(clean_name("<no-reply@accounts.example.com>"), "example");
        assert_eq!(clean_name("x".repeat(100).as_str()).len(), 40);
        assert!(!clean_name("A\u{0}B\nC; DROP").contains(['\0', '\n', ';']));
    }

    #[test]
    fn countdown_extends_the_remaining_time_and_expires() {
        let mut c = Countdown::new(1_000_000, 60);
        assert_eq!(c.remaining(1_000_000), 60_000);
        assert_eq!(c.remaining(1_020_000), 40_000);
        assert!(c.extend(1_020_000));
        assert_eq!(c.remaining(1_020_000), 70_000); // 40 s left + 30 s
        assert!(c.extend(1_020_000));
        assert_eq!(c.remaining(1_020_000), 100_000);
        assert!(!c.expired(1_100_000));
        assert!(c.expired(1_200_000));
        assert!(!c.extend(1_200_000)); // too late
        assert_eq!(c.remaining(1_300_000), 0);
        // never more than ten minutes
        let mut c = Countdown::new(0, 590);
        c.extend(0);
        c.extend(0);
        assert_eq!(c.remaining(0), MAX_REMAINING_MS);
    }

    #[test]
    fn mail_dates_must_be_fresh() {
        let now = chrono::DateTime::parse_from_rfc2822("Wed, 09 Dec 2026 10:10:00 +0000")
            .unwrap()
            .with_timezone(&chrono::Utc);
        assert!(is_recent("Wed, 09 Dec 2026 10:05:00 +0000", now));
        assert!(is_recent("Wed, 09 Dec 2026 11:08:00 +0100", now));
        assert!(!is_recent("Wed, 09 Dec 2026 09:00:00 +0000", now));
        assert!(!is_recent("garbage", now));
    }

    #[tokio::test]
    async fn the_service_shows_extends_and_clears() {
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let c = CodeCatcher::new(bus);
        assert!(!c.extend());
        c.show("123456", "Bank", "Bank", 60);
        assert!(c.extend());
        assert!(!c.tick(now_ms()));
        assert!(c.tick(now_ms() + 200_000));
        let mut shown = 0;
        let mut cleared = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                Event::LoginCode { code, .. } => {
                    assert_eq!(code, "123456");
                    shown += 1;
                }
                Event::LoginCodeCleared => cleared = true,
                _ => {}
            }
        }
        assert_eq!((shown, cleared), (2, true));
        // the web status never carries the code
        c.show("654321", "Bank", "Bank", 60);
        assert!(!c
            .status_json(&CodesConfig::default(), true)
            .to_string()
            .contains("654321"));
    }
}
