//! Incoming room messages: password gate, command dispatch, digests and lecture media.

use super::*;

impl Matrix {
    /// Verify through the gate on a blocking thread (Argon2 takes real time).
    pub(super) async fn gate_check(
        &self,
        sender: &str,
        cmd: Cmd,
        password: Option<String>,
        open_session: bool,
    ) -> Access {
        let gate = self.gate.clone();
        let sender = sender.to_owned();
        tokio::task::spawn_blocking(move || {
            let mut g = gate.lock().unwrap();
            match (open_session, password) {
                (true, Some(p)) => g.open_session(&sender, &p, unix_now()),
                (_, p) => g.check(&sender, cmd.name(), p.as_deref(), unix_now()),
            }
        })
        .await
        .unwrap_or(Access::Disabled)
    }

    /// Handle one message from the sync loop.
    pub async fn handle_message(&self, m: &Incoming) {
        if !self.allow.obeys(&m.sender, &m.room) {
            tracing::warn!(
                "matrix: ignoring a message from a sender or room that is not allowed ({})",
                m.sender
            );
            return;
        }
        self.remember_room(&m.room);
        if let Some(subject) = lecture_tag(&m.body) {
            let name = if subject.is_empty() {
                "#lecture Physics".to_owned()
            } else {
                format!("#lecture {subject}")
            };
            self.reply(
                &m.room,
                &format!(
                    "Send the recording or the board photo itself with \"{name}\" as its caption."
                ),
            )
            .await;
            return;
        }
        match parse_message(&m.body) {
            Parsed::Empty => {}
            Parsed::Later(text) => match self.later.add(&text) {
                Ok(item) => {
                    self.bus.emit(Event::Notification {
                        kind: "matrix".into(),
                        title: "Saved for the desktop".into(),
                        text: item.text.chars().take(80).collect(),
                    });
                    self.reply(&m.room, &format!("Saved for the desktop (#{}).", item.id))
                        .await;
                }
                Err(e) => self.reply(&m.room, &e).await,
            },
            Parsed::Chat(text) => {
                let answer = match self.host.ask(text).await {
                    Ok(a) if !a.trim().is_empty() => trim_reply(&a),
                    Ok(_) => "I have no answer to that.".into(),
                    Err(e) => {
                        tracing::warn!("matrix: assistant failed: {e:#}");
                        "The assistant is not available right now.".into()
                    }
                };
                self.reply(&m.room, &answer).await;
            }
            Parsed::Command { name, args } => self.handle_command(m, &name, &args).await,
        }
    }

    pub(super) async fn handle_command(&self, m: &Incoming, name: &str, args: &str) {
        let Some(cmd) = Cmd::lookup(name) else {
            self.reply(&m.room, &format!("Unknown command. {HELP}"))
                .await;
            return;
        };
        let (own, password) = split_password(cmd, args);
        // A message that may carry a password is removed from the room after it was read.
        let carries_secret = (cmd == Cmd::Auth || cmd.sensitive()) && !args.trim().is_empty();
        let text = self.run_command(m, cmd, &own, password).await;
        if carries_secret {
            match self.api.redact(&m.room, &m.event_id).await {
                Ok(()) => tracing::debug!("matrix: removed a command message from the room"),
                Err(e) => tracing::warn!("matrix: could not remove the password message: {e:#}"),
            }
        }
        self.reply(&m.room, &text).await;
    }

    pub(super) async fn run_command(
        &self,
        m: &Incoming,
        cmd: Cmd,
        own: &[String],
        password: Option<String>,
    ) -> String {
        match cmd {
            Cmd::Help => return HELP.into(),
            Cmd::Status => return self.host.status(),
            Cmd::Temps => return self.host.temps(),
            Cmd::Lock => {
                self.gate.lock().unwrap().end_session(&m.sender);
                return "Command session ended.".into();
            }
            Cmd::Auth => {
                let Some(pw) = password else {
                    return "Usage: /auth <password>".into();
                };
                return match self.gate_check(&m.sender, cmd, Some(pw), true).await {
                    Access::Granted => {
                        let left = self
                            .gate
                            .lock()
                            .unwrap()
                            .session_left(&m.sender, unix_now());
                        format!("Unlocked for {} minutes. /lock ends it.", left.div_ceil(60))
                    }
                    other => access_text(&other),
                };
            }
            _ => {}
        }
        // Sensitive commands: the password gate comes first, then the arguments are looked at.
        match self.gate_check(&m.sender, cmd, password, false).await {
            Access::Granted => {}
            other => return access_text(&other),
        }
        let result = match cmd {
            Cmd::Hotspot => match own.first().map(|s| s.to_lowercase()).as_deref() {
                Some("on") => self.host.hotspot(true).await,
                Some("off") => self.host.hotspot(false).await,
                _ => return "Usage: /hotspot on|off <password>".into(),
            },
            Cmd::Backup => self.host.backup().await,
            Cmd::PcOn => self.host.pc_on().await,
            Cmd::PcRestart => self.host.pc_restart().await,
            _ => return "Unknown command.".into(),
        };
        match result {
            Ok(t) => trim_reply(&t),
            Err(e) => format!("Failed: {}", trim_reply(&format!("{e:#}"))),
        }
    }

    pub(super) async fn handle_digest(self: &Arc<Self>, d: Digest, initial: bool) {
        for room in &d.encrypted_rooms {
            let new = self
                .shared
                .lock()
                .unwrap()
                .encrypted_rooms
                .insert(room.clone());
            if new {
                tracing::warn!(
                    "matrix: room {room} is encrypted; this version cannot read encrypted rooms"
                );
            }
        }
        for (room, sender) in &d.unreadable {
            if self.allow.obeys(sender, room)
                && self
                    .shared
                    .lock()
                    .unwrap()
                    .warned_unreadable
                    .insert(room.clone())
            {
                tracing::warn!("matrix: an allowed sender wrote in an encrypted room ({room}); it cannot be read");
            }
        }
        for (room, inviter) in &d.invites {
            if self.allow.sender_allowed(inviter) && self.allow.room_allowed(room) {
                match self.api.join(room).await {
                    Ok(()) => tracing::info!("matrix: joined a room on invite from {inviter}"),
                    Err(e) => tracing::warn!("matrix: could not join: {e:#}"),
                }
            } else {
                tracing::info!("matrix: ignoring an invite from {inviter}");
            }
        }
        if initial {
            return; // old messages are never acted on
        }
        for c in &d.calls {
            self.on_invite(c).await;
        }
        for s in d.call_signals {
            let active = self
                .active_call
                .lock()
                .unwrap()
                .as_ref()
                .filter(|a| a.call_id == s.call_id)
                .map(|a| a.tx.clone());
            if let Some(tx) = active {
                let _ = tx.send(s);
            }
        }
        for m in &d.messages {
            self.handle_message(m).await;
        }
        for m in &d.lecture_media {
            self.handle_lecture_media(m).await;
        }
    }

    /// `#lecture <Subject>` on a recording or a board photo: download it and hand it to the class recorder.
    pub(super) async fn handle_lecture_media(&self, m: &LectureMedia) {
        const MAX_BYTES: usize = 300 * 1024 * 1024;
        if !self.allow.obeys(&m.sender, &m.room) {
            tracing::warn!(
                "matrix: ignoring a lecture file from a sender or room that is not allowed ({})",
                m.sender
            );
            return;
        }
        let subject = lecture_tag(&m.body)
            .filter(|s| !s.is_empty())
            .or_else(|| lecture_tag(&m.file_name))
            .unwrap_or_default();
        let bytes = match self.api.download(&m.mxc, MAX_BYTES).await {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!("matrix: lecture file not downloaded: {e:#}");
                self.reply(&m.room, "I could not download that file.").await;
                return;
            }
        };
        let when = m.ts_ms / 1000;
        let answer = if m.kind == "audio" {
            self.host
                .lecture_audio(m.file_name.clone(), bytes, subject, when)
                .await
        } else {
            self.host.lecture_photo(bytes, when).await
        };
        self.reply(&m.room, &answer.unwrap_or_else(|e| format!("{e}")))
            .await;
    }
}
