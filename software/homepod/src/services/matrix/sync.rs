//! Parsing of the Matrix `/sync` answer into incoming messages, call events and lecture media.

use super::*;

#[derive(Debug, Clone, PartialEq)]
pub struct Incoming {
    pub room: String,
    pub sender: String,
    pub event_id: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CallInvite {
    pub room: String,
    pub sender: String,
    pub call_id: String,
    pub version: CallVersion,
    /// Version 1: the caller's device.
    pub party_id: Option<String>,
    /// Version 1: who the call is for (absent = anyone in the room).
    pub invitee: Option<String>,
    pub offer_sdp: String,
    /// How long the invite is valid, and how old it was when the homeserver gave it to us.
    pub lifetime_ms: u64,
    pub age_ms: u64,
}

/// A call event other than the invite.
#[derive(Debug, Clone, PartialEq)]
pub enum CallSignalKind {
    /// Candidate lines (`""` = end of candidates).
    Candidates(Vec<String>),
    Hangup(String),
    Reject,
    /// Version 1: the caller picked the answer of this party.
    SelectAnswer(String),
    /// Renegotiation (hold, adding video): not supported, logged.
    Negotiate,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CallSignal {
    pub room: String,
    pub sender: String,
    pub call_id: String,
    pub party_id: Option<String>,
    pub kind: CallSignalKind,
}

pub(super) fn parse_call_invite(room: &str, sender: &str, ev: &Value) -> Option<CallInvite> {
    let c = &ev["content"];
    Some(CallInvite {
        room: room.to_owned(),
        sender: sender.to_owned(),
        call_id: c["call_id"].as_str()?.to_owned(),
        version: CallVersion::parse(&c["version"]),
        party_id: c["party_id"].as_str().map(str::to_owned),
        invitee: c["invitee"].as_str().map(str::to_owned),
        offer_sdp: c
            .pointer("/offer/sdp")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        lifetime_ms: c["lifetime"].as_u64().unwrap_or(0),
        age_ms: ev
            .pointer("/unsigned/age")
            .and_then(Value::as_u64)
            .unwrap_or(0),
    })
}

pub(super) fn parse_call_signal(
    room: &str,
    sender: &str,
    kind: &str,
    ev: &Value,
) -> Option<CallSignal> {
    let c = &ev["content"];
    let kind = match kind {
        "m.call.candidates" => CallSignalKind::Candidates(
            c["candidates"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| x["candidate"].as_str().map(str::to_owned))
                .collect(),
        ),
        "m.call.hangup" => {
            CallSignalKind::Hangup(c["reason"].as_str().unwrap_or("user_hangup").to_owned())
        }
        "m.call.reject" => CallSignalKind::Reject,
        "m.call.select_answer" => {
            CallSignalKind::SelectAnswer(c["selected_party_id"].as_str().unwrap_or("").to_owned())
        }
        "m.call.negotiate" => CallSignalKind::Negotiate,
        _ => return None,
    };
    Some(CallSignal {
        room: room.to_owned(),
        sender: sender.to_owned(),
        call_id: c["call_id"].as_str()?.to_owned(),
        party_id: c["party_id"].as_str().map(str::to_owned),
        kind,
    })
}

/// A recording or whiteboard photo tagged `#lecture <Subject>` (class lecture recorder).
#[derive(Debug, Clone, PartialEq)]
pub struct LectureMedia {
    pub room: String,
    pub sender: String,
    pub event_id: String,
    /// "audio" or "image"
    pub kind: &'static str,
    pub mxc: String,
    pub body: String,
    pub file_name: String,
    /// Upload time (the homeserver's timestamp), milliseconds.
    pub ts_ms: i64,
}

/// The subject of a `#lecture <Subject>` tag in a message ("" = find it); `None` = the message has no such tag.
pub fn lecture_tag(text: &str) -> Option<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let at = words
        .iter()
        .position(|w| w.eq_ignore_ascii_case("#lecture"))?;
    Some(
        words[at + 1..]
            .iter()
            .take_while(|w| !w.starts_with('#'))
            .copied()
            .collect::<Vec<_>>()
            .join(" "),
    )
}

#[derive(Debug, Default, PartialEq)]
pub struct Digest {
    pub next_batch: Option<String>,
    pub lecture_media: Vec<LectureMedia>,
    pub messages: Vec<Incoming>,
    /// (room, inviter)
    pub invites: Vec<(String, String)>,
    pub calls: Vec<CallInvite>,
    /// Candidates, hangups, rejects, select_answer, negotiate (in timeline order).
    pub call_signals: Vec<CallSignal>,
    pub encrypted_rooms: Vec<String>,
    /// (room, sender) of messages that arrived encrypted and cannot be read.
    pub unreadable: Vec<(String, String)>,
}

/// Pull what matters out of one `/sync` answer. `own` = the bot's own user id (ignored as a sender).
pub fn digest_sync(v: &Value, own: &str) -> Digest {
    let mut d = Digest {
        next_batch: v["next_batch"].as_str().map(str::to_owned),
        ..Digest::default()
    };
    if let Some(rooms) = v.pointer("/rooms/join").and_then(Value::as_object) {
        for (room, data) in rooms {
            let events = ["/state/events", "/timeline/events"]
                .iter()
                .filter_map(|p| data.pointer(p).and_then(Value::as_array))
                .flatten();
            for ev in events {
                let sender = ev["sender"].as_str().unwrap_or("");
                match ev["type"].as_str().unwrap_or("") {
                    "m.room.encryption" => {
                        if !d.encrypted_rooms.contains(room) {
                            d.encrypted_rooms.push(room.clone());
                        }
                    }
                    "m.room.encrypted" if sender != own => {
                        d.unreadable.push((room.clone(), sender.to_owned()))
                    }
                    "m.call.invite" if sender != own => {
                        d.calls.extend(parse_call_invite(room, sender, ev))
                    }
                    k @ ("m.call.candidates"
                    | "m.call.hangup"
                    | "m.call.reject"
                    | "m.call.select_answer"
                    | "m.call.negotiate")
                        if sender != own =>
                    {
                        d.call_signals
                            .extend(parse_call_signal(room, sender, k, ev))
                    }
                    "m.room.message" if sender != own => {
                        let c = &ev["content"];
                        let is_edit = c.pointer("/m.relates_to/rel_type").and_then(Value::as_str)
                            == Some("m.replace");
                        if !is_edit
                            && matches!(
                                c["msgtype"].as_str(),
                                Some("m.audio" | "m.image" | "m.file")
                            )
                        {
                            let body = c["body"].as_str().unwrap_or("");
                            let name = c["filename"].as_str().unwrap_or(body);
                            let kind = match c["msgtype"].as_str() {
                                Some("m.image") => Some("image"),
                                Some("m.audio") => Some("audio"),
                                _ if crate::services::lectures_notes::is_audio_file(
                                    std::path::Path::new(name),
                                ) =>
                                {
                                    Some("audio")
                                }
                                _ => None,
                            };
                            if let (Some(kind), Some(mxc), Some(id), true) = (
                                kind,
                                c["url"].as_str(),
                                ev["event_id"].as_str(),
                                lecture_tag(body).is_some()
                                    || lecture_tag(c["filename"].as_str().unwrap_or("")).is_some(),
                            ) {
                                d.lecture_media.push(LectureMedia {
                                    room: room.clone(),
                                    sender: sender.to_owned(),
                                    event_id: id.to_owned(),
                                    kind,
                                    mxc: mxc.to_owned(),
                                    body: body.to_owned(),
                                    file_name: name.to_owned(),
                                    ts_ms: ev["origin_server_ts"].as_i64().unwrap_or(0),
                                });
                            }
                        }
                        if c["msgtype"] == "m.text" && !is_edit {
                            if let (Some(body), Some(id)) =
                                (c["body"].as_str(), ev["event_id"].as_str())
                            {
                                d.messages.push(Incoming {
                                    room: room.clone(),
                                    sender: sender.to_owned(),
                                    event_id: id.to_owned(),
                                    body: body.to_owned(),
                                });
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    if let Some(rooms) = v.pointer("/rooms/invite").and_then(Value::as_object) {
        for (room, data) in rooms {
            let inviter = data
                .pointer("/invite_state/events")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .find(|e| {
                    e["type"] == "m.room.member"
                        && e["state_key"] == own
                        && e.pointer("/content/membership").and_then(Value::as_str)
                            == Some("invite")
                })
                .and_then(|e| e["sender"].as_str());
            if let Some(i) = inviter {
                d.invites.push((room.clone(), i.to_owned()));
            }
        }
    }
    d
}
