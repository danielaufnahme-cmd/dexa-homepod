//! Voice-call handling of the bot: invites, signalling events and the call body.

use super::*;

impl Matrix {
    pub(super) async fn send_call_event(&self, room: &str, kind: &str, content: Value) -> bool {
        match self.api.send_event(room, kind, content).await {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("matrix: could not send {kind}: {e:#}");
                false
            }
        }
    }

    pub(super) async fn on_invite(self: &Arc<Self>, inv: &CallInvite) {
        let encrypted = self
            .shared
            .lock()
            .unwrap()
            .encrypted_rooms
            .contains(&inv.room);
        let active = self
            .active_call
            .lock()
            .unwrap()
            .as_ref()
            .map(|a| a.call_id.clone());
        let own = self.own_id.lock().unwrap().clone();
        match decide_invite(
            inv,
            &self.allow,
            &own,
            encrypted,
            self.calls_available(),
            active.as_deref(),
        ) {
            InviteDecision::Ignore(why) => {
                tracing::info!("matrix: ignoring a call invite from {} ({why})", inv.sender)
            }
            InviteDecision::Busy => {
                tracing::info!("matrix: second call while in a call: busy");
                self.send_call_event(
                    &inv.room,
                    "m.call.hangup",
                    hangup_content(inv, &self.party_id, "user_busy"),
                )
                .await;
            }
            InviteDecision::Decline(text) => {
                tracing::info!("matrix: declining a voice call");
                let (kind, content) = decline_event(inv, &self.party_id);
                self.send_call_event(&inv.room, kind, content).await;
                self.reply(&inv.room, text).await;
            }
            InviteDecision::Accept => {
                let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
                *self.active_call.lock().unwrap() = Some(ActiveCall {
                    call_id: inv.call_id.clone(),
                    tx,
                });
                let me = self.clone();
                let inv = inv.clone();
                tokio::spawn(async move { me.run_call(inv, rx).await });
            }
        }
    }

    pub(super) async fn run_call(
        self: Arc<Self>,
        inv: CallInvite,
        mut sig: tokio::sync::mpsc::UnboundedReceiver<CallSignal>,
    ) {
        let hangup = self.call_body(&inv, &mut sig).await;
        if let Some(reason) = hangup {
            self.send_call_event(
                &inv.room,
                "m.call.hangup",
                hangup_content(&inv, &self.party_id, reason),
            )
            .await;
        }
        let mut a = self.active_call.lock().unwrap();
        if a.as_ref().is_some_and(|a| a.call_id == inv.call_id) {
            *a = None;
        }
        tracing::info!("matrix: call ended");
    }

    /// Where the homeserver's TURN servers (or the configured fallback) answer STUN binding requests.
    pub(super) async fn ice_targets(&self) -> Vec<(String, u16)> {
        let mut uris = Vec::new();
        if self.cfg.turn {
            match tokio::time::timeout(Duration::from_secs(5), self.api.turn_uris()).await {
                Ok(Ok(u)) => uris = u,
                Ok(Err(e)) => tracing::info!("matrix: no TURN servers from the homeserver: {e:#}"),
                Err(_) => tracing::info!("matrix: the TURN server request timed out"),
            }
        }
        if uris.is_empty() {
            uris = self.cfg.stun_fallback.clone();
        }
        stun_targets(&uris)
    }

    /// One call from invite to end. Returns the hangup reason to send (`None` = the other side ended it).
    pub(super) async fn call_body(
        &self,
        inv: &CallInvite,
        sig: &mut tokio::sync::mpsc::UnboundedReceiver<CallSignal>,
    ) -> Option<&'static str> {
        let deps = self.calls.as_ref()?;
        let limits = deps.limits.clone();
        let session = Arc::new(Mutex::new(CallSession::with_listen_in(
            &self.cfg.listen_passphrase,
            self.cfg.listen_in_enabled,
        )));
        let guard = CallGuard::new(self.bus.clone(), session.clone(), self.cfg.call_mute_alarms);
        session.lock().unwrap().ring();
        tracing::info!("matrix: incoming call from {}, answering", inv.sender);
        // Only the caller's own device may steer the call.
        let from_caller = |s: &CallSignal| {
            s.sender == inv.sender
                && (inv.party_id.is_none() || s.party_id.is_none() || s.party_id == inv.party_id)
        };

        let params = MediaParams {
            offer_sdp: inv.offer_sdp.clone(),
            stun: Vec::new(),
            host_ips: deps.host_ips.clone(),
            no_media: limits.no_media,
            vad_threshold: deps.vad_threshold,
        };
        let started = async {
            let stun = self.ice_targets().await;
            deps.media.start(MediaParams { stun, ..params }).await
        };
        let started = tokio::time::timeout(limits.answer, started);
        tokio::pin!(started);
        let mut early: Vec<String> = Vec::new();
        let link = loop {
            tokio::select! {
                r = &mut started => break r,
                s = sig.recv() => match s {
                    None => return None,
                    Some(s) if !from_caller(&s) => {}
                    Some(s) => match s.kind {
                        CallSignalKind::Candidates(c) => early.extend(c),
                        CallSignalKind::Hangup(_) | CallSignalKind::Reject => return None,
                        _ => {}
                    },
                },
            }
        };
        let mut link = match link {
            Ok(Ok(l)) => l,
            Ok(Err(e)) => {
                tracing::warn!("matrix: could not set up the call audio: {e:#}");
                return Some("ice_failed");
            }
            Err(_) => {
                tracing::warn!("matrix: setting up the call audio took too long");
                return Some("ice_failed");
            }
        };
        let ctl = link.ctl.clone();
        let stop = |reason: Option<&'static str>| {
            let _ = ctl.send(MediaCtl::Stop);
            reason
        };
        for c in early.into_iter().filter(|c| !c.trim().is_empty()) {
            let _ = link.ctl.send(MediaCtl::RemoteCandidate(c));
        }
        if !self
            .send_call_event(
                &inv.room,
                "m.call.answer",
                answer_content(inv, &self.party_id, &link.answer_sdp),
            )
            .await
        {
            return stop(Some("unknown_error"));
        }
        session.lock().unwrap().accept();
        guard.apply();
        // The room speaker stays silent for the call: music is paused too (not resumed by itself afterwards).
        if let Some(st) = crate::services::state() {
            st.music.pause();
        }
        let mut cands = link.local_candidates.clone();
        if inv.version == CallVersion::V1 {
            cands.push(String::new()); // end of candidates
        }
        if !cands.is_empty() {
            self.send_call_event(
                &inv.room,
                "m.call.candidates",
                candidates_content(inv, &self.party_id, &audio_mid(&inv.offer_sdp), &cands),
            )
            .await;
        }

        let (utt_tx, utt_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<i16>>();
        let worker = tokio::spawn(speech_worker(
            (deps.brain)(),
            session.clone(),
            link.ctl.clone(),
            self.bus.clone(),
            utt_rx,
        ));
        let answered = tokio::time::Instant::now();
        let mut connected = false;
        let mut tick = tokio::time::interval(Duration::from_millis(200));
        let reason = loop {
            tokio::select! {
                ev = link.events.recv() => match ev {
                    Some(MediaEvent::Connected) => {
                        connected = true;
                        tracing::info!("matrix: call audio connected");
                    }
                    Some(MediaEvent::Utterance(pcm)) => {
                        let _ = utt_tx.send(pcm);
                    }
                    Some(MediaEvent::Ended(why)) => {
                        tracing::info!("matrix: call audio ended: {why}");
                        break Some(if connected { "user_hangup" } else { "ice_failed" });
                    }
                    None => break Some("unknown_error"),
                },
                s = sig.recv() => match s {
                    None => break Some("user_hangup"),
                    Some(s) if !from_caller(&s) => {}
                    Some(s) => match s.kind {
                        CallSignalKind::Candidates(c) => {
                            for c in c.into_iter().filter(|c| !c.trim().is_empty()) {
                                let _ = link.ctl.send(MediaCtl::RemoteCandidate(c));
                            }
                        }
                        CallSignalKind::Hangup(r) => {
                            tracing::info!("matrix: the caller hung up ({r})");
                            break None;
                        }
                        CallSignalKind::Reject => break None,
                        CallSignalKind::SelectAnswer(p) if p != self.party_id => {
                            tracing::info!("matrix: the caller picked another device's answer");
                            break None;
                        }
                        CallSignalKind::SelectAnswer(_) => {}
                        CallSignalKind::Negotiate => tracing::info!("matrix: call renegotiation (hold / video) is not supported; ignored"),
                    },
                },
                _ = tick.tick() => {
                    let since = answered.elapsed();
                    if !connected && since >= limits.connect {
                        tracing::warn!("matrix: no call audio connection after {} s", limits.connect.as_secs());
                        break Some("ice_failed");
                    }
                    if since >= limits.max_call {
                        tracing::info!("matrix: the call reached its maximum length");
                        break Some("user_hangup");
                    }
                    let capped = {
                        let mut s = session.lock().unwrap();
                        let c = s.enforce_listen_cap(std::time::Instant::now(), limits.listen_cap);
                        s.emit_indicator(&self.bus);
                        c
                    };
                    if capped {
                        tracing::info!("matrix: listen-in reached its time cap and ended");
                        let _ = link.ctl.send(MediaCtl::RoomMic(false));
                    }
                }
            }
        };
        worker.abort();
        drop(guard); // speaker gate, listen-in badge and the in-call flag are released here
        stop(reason)
    }
}
