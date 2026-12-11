//! Speech worker of a voice call: transcribe the caller, answer, speak the reply into the call only.

use super::*;

/// Shortest caller utterance that is sent to speech-to-text (0.2 s at 16 kHz).
pub(super) const MIN_UTTERANCE_SAMPLES: usize = 3_200;

/// The caller's utterances, one after the other: transcribe, apply the listen-in rules, let the assistant answer
/// into the call. Nothing here can reach the room speaker: speech is synthesized to PCM and queued on the call.
pub(super) async fn speech_worker(
    brain: Arc<dyn CallBrain>,
    session: Arc<Mutex<CallSession>>,
    ctl: tokio::sync::mpsc::UnboundedSender<MediaCtl>,
    bus: Bus,
    mut utts: tokio::sync::mpsc::UnboundedReceiver<Vec<i16>>,
) {
    while let Some(pcm) = utts.recv().await {
        if pcm.len() < MIN_UTTERANCE_SAMPLES {
            continue;
        }
        let text = match brain.transcribe(pcm).await {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!("matrix call: speech-to-text failed: {e:#}");
                continue;
            }
        };
        if text.trim().is_empty() {
            continue;
        }
        let action = {
            let mut s = session.lock().unwrap();
            let a = s.on_speech(&text);
            s.emit_indicator(&bus);
            a
        };
        match action {
            SpeechAction::Ignore => continue,
            SpeechAction::ListenInChanged(on) => {
                tracing::info!(
                    "matrix call: listen-in {}",
                    if on { "started" } else { "ended" }
                );
                if on {
                    let _ = ctl.send(MediaCtl::ClearPlayback);
                }
                let _ = ctl.send(MediaCtl::RoomMic(on));
                continue;
            }
            SpeechAction::Process => {}
        }
        let (tx, mut rx) = tokio::sync::mpsc::channel::<String>(16);
        let (b2, s2, ctl2) = (brain.clone(), session.clone(), ctl.clone());
        let speaker = tokio::spawn(async move {
            while let Some(sentence) = rx.recv().await {
                speak_into_call(&*b2, &s2, &ctl2, sentence).await;
            }
        });
        if let Err(e) = brain.reply(text, tx).await {
            tracing::warn!("matrix call: the assistant failed: {e:#}");
            let _ = speaker.await;
            speak_into_call(
                &*brain,
                &session,
                &ctl,
                "Sorry, the assistant is not available right now.".into(),
            )
            .await;
            continue;
        }
        let _ = speaker.await;
    }
}

pub(super) async fn speak_into_call(
    brain: &dyn CallBrain,
    session: &Mutex<CallSession>,
    ctl: &tokio::sync::mpsc::UnboundedSender<MediaCtl>,
    text: String,
) {
    let call_only = {
        let s = session.lock().unwrap();
        s.tts_route() == TtsRoute::CallOnly && !s.listening_in()
    };
    if !call_only {
        return; // never into the room, and silent during listen-in
    }
    match brain.synth(text).await {
        Ok((rate, pcm)) if !pcm.is_empty() => {
            let _ = ctl.send(MediaCtl::Play { rate, pcm });
        }
        Ok(_) => {}
        Err(e) => tracing::warn!("matrix call: text-to-speech failed: {e:#}"),
    }
}
