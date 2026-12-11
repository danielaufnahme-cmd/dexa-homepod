//! Allow-list of senders and the chat command parser (`/status`, `/hotspot`, `#later` ...).

use super::*;

/// Who may be obeyed, and where. Default: only the owner.
#[derive(Debug, Clone, Default)]
pub struct AllowList {
    owner: String,
    extra: Vec<String>,
    rooms: Vec<String>,
}

impl AllowList {
    pub fn from_config(c: &MatrixConfig) -> Self {
        Self {
            owner: c.owner.trim().to_owned(),
            extra: c
                .allowed_senders
                .iter()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect(),
            rooms: c
                .allowed_rooms
                .iter()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect(),
        }
    }

    pub fn sender_allowed(&self, sender: &str) -> bool {
        !sender.is_empty()
            && ((!self.owner.is_empty() && sender == self.owner)
                || self.extra.iter().any(|s| s == sender))
    }

    pub fn room_allowed(&self, room: &str) -> bool {
        self.rooms.is_empty() || self.rooms.iter().any(|r| r == room)
    }

    /// Obey this message?
    pub fn obeys(&self, sender: &str, room: &str) -> bool {
        self.sender_allowed(sender) && self.room_allowed(room)
    }
}

// ------------------------------------------------------------- parsing

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmd {
    Status,
    Temps,
    Hotspot,
    Backup,
    PcOn,
    PcRestart,
    Auth,
    Lock,
    Help,
}

impl Cmd {
    pub fn lookup(name: &str) -> Option<Cmd> {
        Some(match name {
            "status" => Cmd::Status,
            "temps" => Cmd::Temps,
            "hotspot" => Cmd::Hotspot,
            "backup" => Cmd::Backup,
            "pc-on" => Cmd::PcOn,
            "pc-restart" => Cmd::PcRestart,
            "auth" => Cmd::Auth,
            "lock" => Cmd::Lock,
            "help" => Cmd::Help,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Cmd::Status => "status",
            Cmd::Temps => "temps",
            Cmd::Hotspot => "hotspot",
            Cmd::Backup => "backup",
            Cmd::PcOn => "pc-on",
            Cmd::PcRestart => "pc-restart",
            Cmd::Auth => "auth",
            Cmd::Lock => "lock",
            Cmd::Help => "help",
        }
    }

    /// Commands that change something and need the command password.
    pub fn sensitive(self) -> bool {
        matches!(
            self,
            Cmd::Hotspot | Cmd::Backup | Cmd::PcOn | Cmd::PcRestart
        )
    }

    /// How many words the command itself takes before an optional password.
    fn own_args(self) -> usize {
        usize::from(self == Cmd::Hotspot)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parsed {
    /// `/<name> <args...>`; the command may be unknown.
    Command {
        name: String,
        args: String,
    },
    /// `#later` / `#desktop` text for the desktop queue.
    Later(String),
    /// Anything else: for the assistant.
    Chat(String),
    Empty,
}

pub fn parse_message(text: &str) -> Parsed {
    let t = text.trim();
    if t.is_empty() {
        return Parsed::Empty;
    }
    if let Some(rest) = t.strip_prefix('/') {
        let (name, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        return Parsed::Command {
            name: name.to_lowercase(),
            args: args.trim().to_owned(),
        };
    }
    let is_tag = |w: &str| w.eq_ignore_ascii_case("#later") || w.eq_ignore_ascii_case("#desktop");
    if t.split_whitespace().any(is_tag) {
        let rest: Vec<&str> = t.split_whitespace().filter(|w| !is_tag(w)).collect();
        return Parsed::Later(rest.join(" "));
    }
    Parsed::Chat(t.to_owned())
}

/// Split the arguments of `cmd` into its own words and the password that may follow them.
/// `/auth hunter2` -> ([], Some("hunter2")); `/hotspot off hunter2` -> (["off"], Some("hunter2")).
pub fn split_password(cmd: Cmd, args: &str) -> (Vec<String>, Option<String>) {
    let mut rest = args.trim();
    let mut own = Vec::new();
    for _ in 0..cmd.own_args() {
        match rest.split_once(char::is_whitespace) {
            Some((w, tail)) => {
                own.push(w.to_owned());
                rest = tail.trim_start();
            }
            None => {
                if !rest.is_empty() {
                    own.push(rest.to_owned());
                }
                rest = "";
                break;
            }
        }
    }
    (own, (!rest.is_empty()).then(|| rest.to_owned()))
}
