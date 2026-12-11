//! The per-call driver: owns the `Rtc`, shuffles audio in and out and ends the call.

use super::resample::Resampler;
use super::{FRAME_48K, MAX_PLAY_SAMPLES, RATE};
use crate::services::matrix::{MediaCtl, MediaEvent};
use crate::voice::mic::{MicFrame, VadRecorder, FRAME_SAMPLES};
use anyhow::{Context, Result};
use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use str0m::format::Codec;
use str0m::media::{Frequency, MediaKind, MediaTime, Mid, Pt};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};
use tokio::net::UdpSocket;
use tokio::sync::{broadcast, mpsc};

/// Where decoded caller audio goes.
#[allow(clippy::large_enum_variant)] // one per call; the small variant only exists in tests
pub(super) enum AudioIn {
    /// Cut into utterances by the VAD (16 kHz) and sent as `MediaEvent::Utterance`.
    Vad {
        to16: Resampler,
        pending: Vec<i16>,
        vad: VadRecorder,
        threshold: f32,
    },
    /// Tests: keep the decoded 48 kHz audio.
    #[cfg(test)]
    Collect(Arc<std::sync::Mutex<Vec<i16>>>),
}

pub(super) struct Driver {
    pub(super) rtc: Rtc,
    pub(super) socks: Vec<(SocketAddr, Arc<UdpSocket>)>,
    pub(super) readers: Vec<tokio::task::JoinHandle<()>>,
    pub(super) net_rx: mpsc::UnboundedReceiver<(Vec<u8>, SocketAddr, SocketAddr)>,
    pub(super) ev_tx: mpsc::UnboundedSender<MediaEvent>,
    pub(super) mid: Option<Mid>,
    pub(super) pt: Option<Pt>,
    pub(super) enc: opus::Encoder,
    pub(super) dec: opus::Decoder,
    pub(super) audio_in: AudioIn,
    pub(super) play: VecDeque<i16>,
    pub(super) mic: Option<broadcast::Receiver<MicFrame>>,
    pub(super) mic_up: Resampler,
    pub(super) mic_buf: VecDeque<i16>,
    pub(super) media_time: u64,
    pub(super) connected: bool,
    pub(super) last_media: Instant,
    pub(super) no_media: Duration,
    pub(super) ended: bool,
}

impl Drop for Driver {
    fn drop(&mut self) {
        for r in &self.readers {
            r.abort();
        }
    }
}

pub(super) fn new_rtc() -> Rtc {
    Rtc::builder()
        .clear_codecs()
        .enable_opus(true, false)
        .set_stats_interval(None)
        .build(Instant::now())
}

pub(super) async fn bind_sockets(ips: &[IpAddr]) -> Result<Vec<(SocketAddr, Arc<UdpSocket>)>> {
    let mut socks = Vec::new();
    for ip in ips {
        match UdpSocket::bind(SocketAddr::new(*ip, 0)).await {
            Ok(s) => socks.push((s.local_addr()?, Arc::new(s))),
            Err(e) => tracing::info!("matrix call: cannot bind a UDP port on {ip}: {e}"),
        }
    }
    anyhow::ensure!(!socks.is_empty(), "no network address to take the call on");
    Ok(socks)
}

impl Driver {
    pub(super) fn new(
        socks: Vec<(SocketAddr, Arc<UdpSocket>)>,
        audio_in: AudioIn,
        no_media: Duration,
    ) -> Result<(Self, mpsc::UnboundedReceiver<MediaEvent>)> {
        let (net_tx, net_rx) = mpsc::unbounded_channel();
        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        let readers = socks
            .iter()
            .map(|(local, sock)| {
                let (local, sock, tx) = (*local, sock.clone(), net_tx.clone());
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 2048];
                    loop {
                        match sock.recv_from(&mut buf).await {
                            Ok((n, src)) => {
                                if tx.send((buf[..n].to_vec(), src, local)).is_err() {
                                    break;
                                }
                            }
                            // An ICMP error from an earlier send: not fatal for UDP.
                            Err(e)
                                if e.kind() == std::io::ErrorKind::ConnectionRefused
                                    || e.kind() == std::io::ErrorKind::ConnectionReset => {}
                            Err(e) => {
                                tracing::info!("matrix call: UDP receive failed: {e}");
                                break;
                            }
                        }
                    }
                })
            })
            .collect();
        let mut enc = opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip)
            .context("Opus encoder")?;
        let _ = enc.set_bitrate(opus::Bitrate::Bits(32_000));
        let d = Driver {
            rtc: new_rtc(),
            socks,
            readers,
            net_rx,
            ev_tx,
            mid: None,
            pt: None,
            enc,
            dec: opus::Decoder::new(RATE, opus::Channels::Mono).context("Opus decoder")?,
            audio_in,
            play: VecDeque::new(),
            mic: None,
            mic_up: Resampler::new(16_000, RATE),
            mic_buf: VecDeque::new(),
            media_time: 0,
            connected: false,
            last_media: Instant::now(),
            no_media,
            ended: false,
        };
        Ok((d, ev_rx))
    }

    /// Add a local candidate (a mutation: drained right after). Returns its SDP line.
    pub(super) fn add_local(&mut self, c: Candidate) -> Option<String> {
        let line = self.rtc.add_local_candidate(c).map(|c| c.to_sdp_string());
        let _ = self.drain();
        line
    }

    pub(super) fn end(&mut self, why: &str) {
        if !self.ended {
            self.ended = true;
            let _ = self.ev_tx.send(MediaEvent::Ended(why.to_owned()));
        }
    }

    /// Poll `rtc` until it only waits for time: send what it transmits, handle its events.
    pub(super) fn drain(&mut self) -> Result<Instant> {
        loop {
            match self.rtc.poll_output()? {
                Output::Timeout(t) => return Ok(t),
                Output::Transmit(t) => {
                    let sock = self
                        .socks
                        .iter()
                        .find(|(a, _)| *a == t.source)
                        .or_else(|| self.socks.first());
                    if let Some((_, s)) = sock {
                        // UDP: a full send buffer just drops the packet.
                        let _ = s.try_send_to(&t.contents, t.destination);
                    }
                }
                Output::Event(e) => self.on_event(e),
            }
        }
    }

    pub(super) fn on_event(&mut self, e: Event) {
        match e {
            Event::Connected => {
                self.connected = true;
                self.last_media = Instant::now();
                let _ = self.ev_tx.send(MediaEvent::Connected);
            }
            Event::MediaAdded(m) if m.kind == MediaKind::Audio && self.mid.is_none() => {
                self.mid = Some(m.mid)
            }
            Event::MediaData(d) => {
                self.last_media = Instant::now();
                let mut pcm = [0i16; 5760];
                match self.dec.decode(&d.data, &mut pcm, false) {
                    Ok(n) => self.caller_audio(&pcm[..n]),
                    Err(e) => tracing::debug!("matrix call: Opus decode: {e}"),
                }
            }
            Event::IceConnectionStateChange(s) => tracing::debug!("matrix call: ICE {s:?}"),
            Event::Closed => self.end("the caller closed the connection"),
            _ => {}
        }
    }

    pub(super) fn caller_audio(&mut self, pcm48: &[i16]) {
        match &mut self.audio_in {
            AudioIn::Vad {
                to16,
                pending,
                vad,
                threshold,
            } => {
                to16.process(pcm48, pending);
                let (frames, rest) = pending.as_chunks::<FRAME_SAMPLES>();
                let mut utterances = Vec::new();
                for frame in frames {
                    if let Some(done) = vad.push(frame) {
                        if !done.is_empty() {
                            utterances.push(done);
                        }
                        *vad = VadRecorder::new(*threshold);
                    }
                }
                *pending = rest.to_vec();
                for u in utterances {
                    let _ = self.ev_tx.send(MediaEvent::Utterance(u));
                }
            }
            #[cfg(test)]
            AudioIn::Collect(all) => all.lock().unwrap().extend_from_slice(pcm48),
        }
    }

    pub(super) fn on_ctl(&mut self, c: MediaCtl) {
        match c {
            MediaCtl::RemoteCandidate(line) => {
                let line = line.trim().trim_start_matches("a=");
                match Candidate::from_sdp_string(line) {
                    Ok(c) if c.proto() == Protocol::Udp => self.rtc.add_remote_candidate(c),
                    Ok(_) => {}
                    // mDNS (.local) host names and TCP candidates cannot be used.
                    Err(e) => tracing::debug!("matrix call: unusable remote candidate: {e}"),
                }
            }
            MediaCtl::Play { rate, pcm } => {
                let pcm = Resampler::convert(rate, RATE, &pcm);
                let room = MAX_PLAY_SAMPLES.saturating_sub(self.play.len());
                self.play.extend(pcm.into_iter().take(room));
            }
            MediaCtl::ClearPlayback => self.play.clear(),
            MediaCtl::RoomMic(on) => {
                self.mic_buf.clear();
                self.mic = if on {
                    let rx = crate::voice::mic_handle().map(|m| m.subscribe());
                    if rx.is_none() {
                        tracing::info!(
                            "matrix call: no microphone on this device; listen-in sends silence"
                        );
                    }
                    rx
                } else {
                    None
                };
            }
            MediaCtl::Stop => {}
        }
    }

    /// Every 20 ms: one Opus frame to the caller (assistant speech, the room during listen-in, or silence).
    pub(super) fn send_frame(&mut self) -> Result<()> {
        if self.connected && self.last_media.elapsed() >= self.no_media {
            self.end("no audio from the caller");
            return Ok(());
        }
        let mut frame = [0i16; FRAME_48K];
        if let Some(rx) = self.mic.as_mut() {
            let muted = crate::voice::mic_muted();
            loop {
                match rx.try_recv() {
                    Ok(f) => {
                        let samples: &[i16] = if muted { &[0; FRAME_SAMPLES] } else { &f[..] };
                        let mut up = Vec::with_capacity(FRAME_SAMPLES * 3);
                        self.mic_up.process(samples, &mut up);
                        self.mic_buf.extend(up);
                    }
                    Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
            while self.mic_buf.len() > RATE as usize / 2 {
                self.mic_buf.pop_front(); // never more than 0.5 s behind the room
            }
            for (d, s) in frame
                .iter_mut()
                .zip(self.mic_buf.drain(..FRAME_48K.min(self.mic_buf.len())))
            {
                *d = s;
            }
        } else {
            for (d, s) in frame
                .iter_mut()
                .zip(self.play.drain(..FRAME_48K.min(self.play.len())))
            {
                *d = s;
            }
        }
        let (true, Some(mid)) = (self.connected, self.mid) else {
            return Ok(());
        };
        if self.pt.is_none() {
            self.pt = self.rtc.writer(mid).and_then(|w| {
                w.payload_params()
                    .find(|p| p.spec().codec == Codec::Opus)
                    .map(|p| p.pt())
            });
        }
        let Some(pt) = self.pt else { return Ok(()) };
        let mut out = [0u8; 1500];
        let n = self.enc.encode(&frame, &mut out).context("Opus encode")?;
        let time = MediaTime::new(self.media_time, Frequency::FORTY_EIGHT_KHZ);
        self.media_time += FRAME_48K as u64;
        if let Some(w) = self.rtc.writer(mid) {
            w.write(pt, Instant::now(), time, out[..n].to_vec())?;
        }
        Ok(())
    }

    pub(super) async fn run(mut self, mut ctl: mpsc::UnboundedReceiver<MediaCtl>) {
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            let timeout = match self.drain() {
                Ok(t) => t,
                Err(e) => {
                    self.end(&format!("WebRTC error: {e}"));
                    break;
                }
            };
            if self.ended || !self.rtc.is_alive() {
                self.end("the connection closed");
                break;
            }
            let result = tokio::select! {
                c = ctl.recv() => match c {
                    None | Some(MediaCtl::Stop) => {
                        // Polite end: RTCP BYE and DTLS close_notify go out before the sockets close.
                        if self.rtc.close().is_ok() {
                            let _ = self.drain();
                        }
                        self.rtc.disconnect();
                        break;
                    }
                    Some(c) => {
                        self.on_ctl(c);
                        Ok(())
                    }
                },
                p = self.net_rx.recv() => match p {
                    Some((buf, source, destination)) => match buf.as_slice().try_into() {
                        Ok(contents) => {
                            let input = Input::Receive(Instant::now(), Receive { proto: Protocol::Udp, source, destination, contents });
                            if self.rtc.accepts(&input) { self.rtc.handle_input(input).map_err(anyhow::Error::from) } else { Ok(()) }
                        }
                        Err(_) => Ok(()),
                    },
                    None => {
                        self.end("the network sockets closed");
                        break;
                    }
                },
                _ = tokio::time::sleep_until(tokio::time::Instant::from_std(timeout)) => {
                    self.rtc.handle_input(Input::Timeout(Instant::now())).map_err(anyhow::Error::from)
                }
                _ = tick.tick() => self.send_frame(),
            };
            if let Err(e) = result {
                self.end(&format!("call audio error: {e:#}"));
                break;
            }
        }
    }
}
