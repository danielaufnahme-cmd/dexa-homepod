//! Media of a Matrix voice call (cargo feature `calls`): WebRTC with str0m (sans-IO, pure-Rust crypto), Opus
//! through libopus, a small polyphase resampler, a STUN binding client for our public address, and the VAD that
//! cuts the caller's speech into utterances. The signalling and every call rule live in `matrix.rs`.
//!
//! One tokio task per call drives the `Rtc` (str0m's rule: every mutation is followed by a full drain of
//! `poll_output`). Audio out is a steady 20 ms Opus frame: the assistant's queued speech, the room microphone
//! during listen-in, or silence. Nothing here ever touches the local speaker.
//!
//! Not implemented: a TURN client (no relay candidate of our own; the caller's TURN relay plus our STUN
//! address covers usual home NATs), renegotiation (`m.call.negotiate`), video, DTMF.

use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use str0m::change::SdpOffer;
use str0m::format::Codec;
use str0m::media::{Frequency, MediaKind, MediaTime, Mid, Pt};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};
use tokio::net::UdpSocket;
use tokio::sync::{broadcast, mpsc};

use super::matrix::{Fut, MediaCtl, MediaEvent, MediaFactory, MediaLink, MediaParams};
use crate::voice::mic::{MicFrame, VadRecorder, FRAME_SAMPLES};

/// Opus in WebRTC: 48 kHz; we send mono 20 ms frames.
const RATE: u32 = 48_000;
const FRAME_48K: usize = 960;
/// At most this much assistant speech waits in the queue (2 minutes).
const MAX_PLAY_SAMPLES: usize = RATE as usize * 120;
const MAX_HOST_IPS: usize = 4;

// ------------------------------------------------------------- resampler

/// Streaming rational resampler (`up`/`down`), windowed-sinc polyphase FIR. Mono, i16 in and out.
pub struct Resampler {
    up: usize,
    down: usize,
    /// Taps per phase.
    k: usize,
    h: Vec<f32>,
    buf: VecDeque<f32>,
    /// Input index of `buf[0]`.
    base: u64,
    /// Up-sampled index of the next output sample.
    next_u: u64,
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

impl Resampler {
    pub fn new(from_hz: u32, to_hz: u32) -> Self {
        let g = gcd(from_hz as usize, to_hz as usize).max(1);
        let (up, down) = (to_hz as usize / g, from_hz as usize / g);
        let k = 32 * up.max(down) / up + 1;
        let n = up * k;
        let fc = 0.45 / up.max(down) as f64; // cycles per up-sampled sample, a little under the lower Nyquist
        let mid = (n - 1) as f64 / 2.0;
        let h = (0..n)
            .map(|i| {
                let x = i as f64 - mid;
                let sinc = if x.abs() < 1e-9 {
                    2.0 * fc
                } else {
                    (2.0 * std::f64::consts::PI * fc * x).sin() / (std::f64::consts::PI * x)
                };
                let w = 0.42 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (n - 1) as f64).cos()
                    + 0.08 * (4.0 * std::f64::consts::PI * i as f64 / (n - 1) as f64).cos();
                (sinc * w * up as f64) as f32
            })
            .collect();
        Self {
            up,
            down,
            k,
            h,
            buf: VecDeque::new(),
            base: 0,
            next_u: 0,
        }
    }

    pub fn process(&mut self, input: &[i16], out: &mut Vec<i16>) {
        self.buf.extend(input.iter().map(|&s| s as f32));
        let end = self.base + self.buf.len() as u64; // one past the last input index
        let (up, k) = (self.up as u64, self.k as u64);
        while self.next_u / up < end {
            let u = self.next_u;
            let last = u / up;
            let mut acc = 0.0f32;
            for j in 0..k {
                let Some(i) = last.checked_sub(j) else { break };
                if i < self.base {
                    break;
                }
                let tap = (u - i * up) as usize;
                if tap >= self.h.len() {
                    break;
                }
                acc += self.h[tap] * self.buf[(i - self.base) as usize];
            }
            out.push(acc.round().clamp(-32768.0, 32767.0) as i16);
            self.next_u += self.down as u64;
        }
        // Keep the last `k` inputs the next output still needs.
        let need_from = (self.next_u / up).saturating_sub(k - 1);
        while self.base < need_from && !self.buf.is_empty() {
            self.buf.pop_front();
            self.base += 1;
        }
    }

    /// Resample a whole clip (the filter tail is flushed with silence).
    pub fn convert(from_hz: u32, to_hz: u32, input: &[i16]) -> Vec<i16> {
        if from_hz == to_hz {
            return input.to_vec();
        }
        let mut r = Resampler::new(from_hz, to_hz);
        let mut out =
            Vec::with_capacity(input.len() * to_hz as usize / from_hz.max(1) as usize + 64);
        r.process(input, &mut out);
        r.process(&vec![0; r.k], &mut out);
        out
    }
}

// ------------------------------------------------------------- STUN binding (our public address)

const STUN_MAGIC: u32 = 0x2112_A442;

fn stun_txid() -> [u8; 12] {
    use std::hash::{BuildHasher, Hasher};
    let mut id = [0u8; 12];
    for (n, chunk) in id.chunks_mut(8).enumerate() {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(n as u64);
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        chunk.copy_from_slice(&h.finish().to_be_bytes()[..chunk.len()]);
    }
    id
}

pub fn stun_binding_request(txid: &[u8; 12]) -> Vec<u8> {
    let mut m = Vec::with_capacity(20);
    m.extend_from_slice(&0x0001u16.to_be_bytes());
    m.extend_from_slice(&0u16.to_be_bytes());
    m.extend_from_slice(&STUN_MAGIC.to_be_bytes());
    m.extend_from_slice(txid);
    m
}

/// The mapped address of a Binding success response to `txid` (XOR-MAPPED-ADDRESS, or MAPPED-ADDRESS).
pub fn parse_stun_response(msg: &[u8], txid: &[u8; 12]) -> Option<SocketAddr> {
    if msg.len() < 20
        || u16::from_be_bytes([msg[0], msg[1]]) != 0x0101
        || msg[4..8] != STUN_MAGIC.to_be_bytes()
        || &msg[8..20] != txid
    {
        return None;
    }
    let len = (u16::from_be_bytes([msg[2], msg[3]]) as usize).min(msg.len() - 20);
    let attrs = &msg[20..20 + len];
    let mut pos = 0;
    let mut plain = None;
    while pos + 4 <= attrs.len() {
        let typ = u16::from_be_bytes([attrs[pos], attrs[pos + 1]]);
        let alen = u16::from_be_bytes([attrs[pos + 2], attrs[pos + 3]]) as usize;
        let Some(v) = attrs.get(pos + 4..pos + 4 + alen) else {
            break;
        };
        if (typ == 0x0020 || typ == 0x0001) && v.len() >= 8 {
            let xor = typ == 0x0020;
            let port =
                u16::from_be_bytes([v[2], v[3]]) ^ if xor { (STUN_MAGIC >> 16) as u16 } else { 0 };
            let ip: Option<IpAddr> = match v[1] {
                1 => {
                    let raw = u32::from_be_bytes([v[4], v[5], v[6], v[7]])
                        ^ if xor { STUN_MAGIC } else { 0 };
                    Some(IpAddr::from(raw.to_be_bytes()))
                }
                2 if v.len() >= 20 => {
                    let mut b = [0u8; 16];
                    b.copy_from_slice(&v[4..20]);
                    if xor {
                        let mut key = [0u8; 16];
                        key[..4].copy_from_slice(&STUN_MAGIC.to_be_bytes());
                        key[4..].copy_from_slice(txid);
                        for (x, k) in b.iter_mut().zip(key) {
                            *x ^= k;
                        }
                    }
                    Some(IpAddr::from(b))
                }
                _ => None,
            };
            if let Some(ip) = ip {
                let a = SocketAddr::new(ip, port);
                if xor {
                    return Some(a);
                }
                plain = Some(a);
            }
        }
        pos += 4 + alen.div_ceil(4) * 4;
    }
    plain
}

/// Ask the STUN servers for our public address as seen from `sock` (all at once, at most ~1.5 s).
async fn discover_public(sock: &UdpSocket, targets: &[(String, u16)]) -> Option<SocketAddr> {
    let mut sent: Vec<[u8; 12]> = Vec::new();
    for (host, port) in targets.iter().take(4) {
        let Ok(Ok(addrs)) = tokio::time::timeout(
            Duration::from_secs(2),
            tokio::net::lookup_host((host.as_str(), *port)),
        )
        .await
        else {
            tracing::info!("matrix call: cannot resolve the STUN server {host}");
            continue;
        };
        for addr in addrs.filter(|a| a.is_ipv4()).take(1) {
            let id = stun_txid();
            if sock.send_to(&stun_binding_request(&id), addr).await.is_ok() {
                sent.push(id);
            }
        }
    }
    if sent.is_empty() {
        return None;
    }
    let deadline = tokio::time::Instant::now() + Duration::from_millis(1500);
    let mut buf = [0u8; 600];
    while let Ok(Ok((n, _))) = tokio::time::timeout_at(deadline, sock.recv_from(&mut buf)).await {
        if let Some(a) = sent
            .iter()
            .find_map(|id| parse_stun_response(&buf[..n], id))
        {
            return Some(a);
        }
    }
    None
}

/// Up, non-loopback, non-link-local IPv4 addresses of this device.
fn local_ipv4s() -> Vec<IpAddr> {
    let mut out = Vec::new();
    // SAFETY: getifaddrs/freeifaddrs as documented; every pointer is checked before use.
    unsafe {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut ifap) != 0 {
            return out;
        }
        let mut cur = ifap;
        while !cur.is_null() {
            let ifa = &*cur;
            let up = ifa.ifa_flags & (libc::IFF_UP as u32) != 0
                && ifa.ifa_flags & (libc::IFF_LOOPBACK as u32) == 0;
            if up
                && !ifa.ifa_addr.is_null()
                && i32::from((*ifa.ifa_addr).sa_family) == libc::AF_INET
            {
                let sin = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                let ip = std::net::Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                if !ip.is_link_local() && !ip.is_unspecified() && !out.contains(&IpAddr::V4(ip)) {
                    out.push(IpAddr::V4(ip));
                }
            }
            cur = ifa.ifa_next;
        }
        libc::freeifaddrs(ifap);
    }
    out.truncate(MAX_HOST_IPS);
    out
}

// ------------------------------------------------------------- the peer connection driver

/// Where decoded caller audio goes.
#[allow(clippy::large_enum_variant)] // one per call; the small variant only exists in tests
enum AudioIn {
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

struct Driver {
    rtc: Rtc,
    socks: Vec<(SocketAddr, Arc<UdpSocket>)>,
    readers: Vec<tokio::task::JoinHandle<()>>,
    net_rx: mpsc::UnboundedReceiver<(Vec<u8>, SocketAddr, SocketAddr)>,
    ev_tx: mpsc::UnboundedSender<MediaEvent>,
    mid: Option<Mid>,
    pt: Option<Pt>,
    enc: opus::Encoder,
    dec: opus::Decoder,
    audio_in: AudioIn,
    play: VecDeque<i16>,
    mic: Option<broadcast::Receiver<MicFrame>>,
    mic_up: Resampler,
    mic_buf: VecDeque<i16>,
    media_time: u64,
    connected: bool,
    last_media: Instant,
    no_media: Duration,
    ended: bool,
}

impl Drop for Driver {
    fn drop(&mut self) {
        for r in &self.readers {
            r.abort();
        }
    }
}

fn new_rtc() -> Rtc {
    Rtc::builder()
        .clear_codecs()
        .enable_opus(true, false)
        .set_stats_interval(None)
        .build(Instant::now())
}

async fn bind_sockets(ips: &[IpAddr]) -> Result<Vec<(SocketAddr, Arc<UdpSocket>)>> {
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
    fn new(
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
    fn add_local(&mut self, c: Candidate) -> Option<String> {
        let line = self.rtc.add_local_candidate(c).map(|c| c.to_sdp_string());
        let _ = self.drain();
        line
    }

    fn end(&mut self, why: &str) {
        if !self.ended {
            self.ended = true;
            let _ = self.ev_tx.send(MediaEvent::Ended(why.to_owned()));
        }
    }

    /// Poll `rtc` until it only waits for time: send what it transmits, handle its events.
    fn drain(&mut self) -> Result<Instant> {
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

    fn on_event(&mut self, e: Event) {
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

    fn caller_audio(&mut self, pcm48: &[i16]) {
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

    fn on_ctl(&mut self, c: MediaCtl) {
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
    fn send_frame(&mut self) -> Result<()> {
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

    async fn run(mut self, mut ctl: mpsc::UnboundedReceiver<MediaCtl>) {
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

// ------------------------------------------------------------- the factory used by the bot

/// Answers a call offer with str0m and runs the media until the call ends.
pub struct Str0mFactory;

impl MediaFactory for Str0mFactory {
    fn start(&self, p: MediaParams) -> Fut<Result<MediaLink>> {
        Box::pin(answer_offer(p))
    }
}

async fn answer_offer(p: MediaParams) -> Result<MediaLink> {
    let offer = SdpOffer::from_sdp_string(&p.offer_sdp)
        .map_err(|e| anyhow::anyhow!("the call offer is not valid SDP: {e}"))?;
    let ips = p.host_ips.clone().unwrap_or_else(local_ipv4s);
    let socks = bind_sockets(&ips).await?;
    let public = if p.stun.is_empty() {
        None
    } else {
        discover_public(&socks[0].1, &p.stun).await
    };
    let primary = socks[0].0;
    let audio_in = AudioIn::Vad {
        to16: Resampler::new(RATE, 16_000),
        pending: Vec::new(),
        vad: VadRecorder::new(p.vad_threshold),
        threshold: p.vad_threshold,
    };
    let (mut d, events) = Driver::new(socks, audio_in, p.no_media)?;
    let mut lines = Vec::new();
    for (addr, _) in d.socks.clone() {
        if let Ok(c) = Candidate::host(addr, "udp") {
            lines.extend(d.add_local(c));
        }
    }
    match public {
        Some(pub_addr) if pub_addr != primary => {
            tracing::info!("matrix call: public address found through STUN");
            if let Ok(c) = Candidate::server_reflexive(pub_addr, primary, "udp") {
                lines.extend(d.add_local(c));
            }
        }
        Some(_) => {}
        None if !p.stun.is_empty() => {
            tracing::info!("matrix call: no STUN answer; only local addresses are offered")
        }
        None => tracing::info!(
            "matrix call: no STUN/TURN server known; only local addresses are offered"
        ),
    }
    let answer = d
        .rtc
        .sdp_api()
        .accept_offer(offer)
        .map_err(|e| anyhow::anyhow!("cannot answer the call offer: {e}"))?;
    d.drain()?;
    let mid = Mid::from(super::matrix::audio_mid(&p.offer_sdp).as_str());
    anyhow::ensure!(
        d.rtc
            .media(mid)
            .is_some_and(|m| m.kind() == MediaKind::Audio),
        "the call offer has no audio we can take"
    );
    d.mid = Some(mid);
    let (ctl, ctl_rx) = mpsc::unbounded_channel();
    tokio::spawn(d.run(ctl_rx));
    Ok(MediaLink {
        answer_sdp: answer.to_sdp_string(),
        local_candidates: lines,
        ctl,
        events,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use str0m::change::SdpPendingOffer;

    fn sine(rate: u32, hz: f32, secs: f32, amp: f32) -> Vec<i16> {
        (0..(rate as f32 * secs) as usize)
            .map(|i| {
                ((2.0 * std::f32::consts::PI * hz * i as f32 / rate as f32).sin() * amp) as i16
            })
            .collect()
    }

    fn rms(x: &[i16]) -> f32 {
        (x.iter().map(|&s| (s as f32).powi(2)).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    /// Power of `hz` relative to the total (Goertzel), 0..1.
    fn tone_share(x: &[i16], rate: u32, hz: f32) -> f32 {
        let w = 2.0 * std::f32::consts::PI * hz / rate as f32;
        let (mut s1, mut s2) = (0.0f32, 0.0f32);
        for &v in x {
            let s = v as f32 + 2.0 * w.cos() * s1 - s2;
            s2 = s1;
            s1 = s;
        }
        let p = s1 * s1 + s2 * s2 - 2.0 * w.cos() * s1 * s2;
        let total: f32 = x.iter().map(|&s| (s as f32).powi(2)).sum::<f32>() * x.len() as f32 / 2.0;
        p / total.max(1.0)
    }

    #[test]
    fn resampler_keeps_a_sine_through_48k_16k_24k() {
        for (from, to, hz) in [
            (48_000, 16_000, 440.0),
            (16_000, 48_000, 440.0),
            (24_000, 48_000, 1000.0),
            (48_000, 24_000, 3000.0),
        ] {
            let x = sine(from, hz, 1.0, 10_000.0);
            let y = Resampler::convert(from, to, &x);
            let expect = x.len() as f32 * to as f32 / from as f32;
            assert!(
                (y.len() as f32 - expect).abs() < 200.0,
                "{from}->{to}: {} samples, expected about {expect}",
                y.len()
            );
            let mid = &y[y.len() / 4..y.len() * 3 / 4];
            let ratio = rms(mid) / rms(&x);
            assert!(
                (0.95..1.05).contains(&ratio),
                "{from}->{to}: level ratio {ratio}"
            );
            assert!(
                tone_share(mid, to, hz) > 0.9,
                "{from}->{to}: the tone is not clean"
            );
        }
        // Streaming in odd chunks gives the same as one block.
        let x = sine(48_000, 300.0, 0.5, 8_000.0);
        let mut r = Resampler::new(48_000, 16_000);
        let mut chunked = Vec::new();
        for c in x.chunks(337) {
            r.process(c, &mut chunked);
        }
        let mut r2 = Resampler::new(48_000, 16_000);
        let mut whole = Vec::new();
        r2.process(&x, &mut whole);
        assert_eq!(chunked, whole);
        // Above the new Nyquist is filtered out (7.9 kHz would alias at 16 kHz).
        let hi = Resampler::convert(48_000, 16_000, &sine(48_000, 11_000.0, 0.5, 10_000.0));
        assert!(
            rms(&hi[1000..7000]) < 300.0,
            "aliasing: {}",
            rms(&hi[1000..7000])
        );
    }

    #[test]
    fn opus_and_resampler_round_trip_a_sine() {
        // 16 kHz (what STT sees) -> 48 kHz -> Opus 20 ms frames -> decode -> 16 kHz.
        let x16 = sine(16_000, 440.0, 1.0, 8_000.0);
        let x48 = Resampler::convert(16_000, RATE, &x16);
        let mut enc =
            opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip).unwrap();
        let mut dec = opus::Decoder::new(RATE, opus::Channels::Mono).unwrap();
        let mut out48 = Vec::new();
        let mut buf = [0u8; 1500];
        let mut pcm = [0i16; 5760];
        for f in x48.as_chunks::<FRAME_48K>().0 {
            let n = enc.encode(f, &mut buf).unwrap();
            assert!(n > 0 && n < 400, "frame of {n} bytes");
            let m = dec.decode(&buf[..n], &mut pcm, false).unwrap();
            assert_eq!(m, FRAME_48K);
            out48.extend_from_slice(&pcm[..m]);
        }
        let y16 = Resampler::convert(RATE, 16_000, &out48);
        let mid = &y16[3_000..13_000];
        let ratio = rms(mid) / rms(&x16[3_000..13_000]);
        assert!((0.8..1.2).contains(&ratio), "level ratio {ratio}");
        assert!(
            tone_share(mid, 16_000, 440.0) > 0.85,
            "tone share {}",
            tone_share(mid, 16_000, 440.0)
        );
        assert!(tone_share(mid, 16_000, 880.0) < 0.05);
    }

    #[test]
    fn stun_responses_are_parsed() {
        let id = [7u8; 12];
        let req = stun_binding_request(&id);
        assert_eq!(req.len(), 20);
        assert_eq!(&req[..2], &[0, 1]);
        let resp = fake_stun_response(&req, "203.0.113.7:40000".parse().unwrap()).unwrap();
        assert_eq!(
            parse_stun_response(&resp, &id),
            Some("203.0.113.7:40000".parse().unwrap())
        );
        assert_eq!(
            parse_stun_response(&resp, &[8u8; 12]),
            None,
            "another transaction"
        );
        assert_eq!(parse_stun_response(&resp[..19], &id), None);
        let mut bad = resp.clone();
        bad[0] = 0x01;
        bad[1] = 0x11; // error response
        assert_eq!(parse_stun_response(&bad, &id), None);
    }

    /// A Binding success with XOR-MAPPED-ADDRESS `mapped` (IPv4) for request `req`.
    fn fake_stun_response(req: &[u8], mapped: SocketAddr) -> Option<Vec<u8>> {
        if req.len() < 20 || req[..2] != [0, 1] {
            return None;
        }
        let SocketAddr::V4(m) = mapped else {
            return None;
        };
        let mut r = vec![0x01, 0x01, 0, 12];
        r.extend_from_slice(&req[4..20]);
        r.extend_from_slice(&[0x00, 0x20, 0, 8, 0, 1]);
        r.extend_from_slice(&(m.port() ^ (STUN_MAGIC >> 16) as u16).to_be_bytes());
        r.extend_from_slice(&(u32::from(*m.ip()) ^ STUN_MAGIC).to_be_bytes());
        Some(r)
    }

    /// A browser-like (libwebrtc) audio offer as Element sends it, with ICE credentials and a fingerprint.
    fn browser_offer() -> String {
        [
            "v=0",
            "o=- 4611731400430051336 2 IN IP4 127.0.0.1",
            "s=-",
            "t=0 0",
            "a=group:BUNDLE 0",
            "a=extmap-allow-mixed",
            "a=msid-semantic: WMS stream",
            "m=audio 9 UDP/TLS/RTP/SAVPF 111 63 9 0 8 13 110 126",
            "c=IN IP4 0.0.0.0",
            "a=rtcp:9 IN IP4 0.0.0.0",
            "a=ice-ufrag:Kq3n",
            "a=ice-pwd:ePf3sCbZB1D9q5b6VQdz0V7A",
            "a=ice-options:trickle",
            "a=fingerprint:sha-256 7C:93:85:40:4F:22:6A:CE:94:EC:8F:F9:0E:8B:6C:45:2D:F3:11:52:0B:41:79:91:8B:6E:57:39:6A:1F:0E:12",
            "a=setup:actpass",
            "a=mid:0",
            "a=extmap:1 urn:ietf:params:rtp-hdrext:ssrc-audio-level",
            "a=extmap:3 http://www.ietf.org/id/draft-holmer-rmcat-transport-wide-cc-extensions-01",
            "a=sendrecv",
            "a=msid:stream track",
            "a=rtcp-mux",
            "a=rtpmap:111 opus/48000/2",
            "a=rtcp-fb:111 transport-cc",
            "a=fmtp:111 minptime=10;useinbandfec=1",
            "a=rtpmap:63 red/48000/2",
            "a=fmtp:63 111/111",
            "a=rtpmap:9 G722/8000",
            "a=rtpmap:0 PCMU/8000",
            "a=rtpmap:8 PCMA/8000",
            "a=rtpmap:13 CN/8000",
            "a=rtpmap:110 telephone-event/48000",
            "a=rtpmap:126 telephone-event/8000",
            "a=ssrc:1001 cname:abcdEFGH",
            "",
        ]
        .join("\r\n")
    }

    #[tokio::test]
    async fn a_browser_offer_is_answered_with_opus_and_our_candidates() {
        // A fake STUN server on loopback that says our public address is 203.0.113.7:40000.
        let stun = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let stun_port = stun.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut buf = [0u8; 600];
            while let Ok((n, from)) = stun.recv_from(&mut buf).await {
                if let Some(r) = fake_stun_response(&buf[..n], "203.0.113.7:40000".parse().unwrap())
                {
                    let _ = stun.send_to(&r, from).await;
                }
            }
        });
        let link = answer_offer(MediaParams {
            offer_sdp: browser_offer(),
            stun: vec![("127.0.0.1".into(), stun_port)],
            host_ips: Some(vec!["127.0.0.1".parse().unwrap()]),
            no_media: Duration::from_secs(30),
            vad_threshold: 450.0,
        })
        .await
        .unwrap();
        let a = &link.answer_sdp;
        assert!(a.contains("m=audio") && a.contains("opus/48000/2"), "{a}");
        assert!(
            a.contains("a=mid:0")
                && a.contains("a=fingerprint:sha-256")
                && a.contains("a=ice-ufrag:"),
            "{a}"
        );
        assert!(a.contains("a=sendrecv"), "{a}");
        assert!(
            !a.contains("PCMU") && !a.contains("G722"),
            "only Opus is accepted: {a}"
        );
        assert!(
            link.local_candidates
                .iter()
                .any(|c| c.contains("127.0.0.1") && c.contains("typ host")),
            "{:?}",
            link.local_candidates
        );
        assert!(
            link.local_candidates
                .iter()
                .any(|c| c.contains("203.0.113.7 40000 typ srflx")),
            "{:?}",
            link.local_candidates
        );
        assert!(link
            .local_candidates
            .iter()
            .all(|c| c.starts_with("candidate:")));
        link.ctl.send(MediaCtl::Stop).unwrap();
        // Garbage is refused, not panicked on.
        let bad = MediaParams {
            offer_sdp: "hello".into(),
            stun: vec![],
            host_ips: Some(vec!["127.0.0.1".parse().unwrap()]),
            no_media: Duration::from_secs(1),
            vad_threshold: 450.0,
        };
        assert!(answer_offer(bad).await.is_err());
    }

    /// The other end of the loopback call ("the phone"): a second str0m peer that makes the offer and
    /// keeps whatever audio it receives.
    async fn phone() -> (
        Driver,
        mpsc::UnboundedReceiver<MediaEvent>,
        SdpPendingOffer,
        String,
        Arc<Mutex<Vec<i16>>>,
    ) {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let socks = bind_sockets(&["127.0.0.1".parse().unwrap()]).await.unwrap();
        let (mut d, ev) = Driver::new(
            socks,
            AudioIn::Collect(heard.clone()),
            Duration::from_secs(30),
        )
        .unwrap();
        let addr = d.socks[0].0;
        d.add_local(Candidate::host(addr, "udp").unwrap());
        let mut change = d.rtc.sdp_api();
        let mid = change.add_media(
            MediaKind::Audio,
            str0m::media::Direction::SendRecv,
            None,
            None,
            None,
        );
        let (offer, pending) = change.apply().unwrap();
        d.drain().unwrap();
        d.mid = Some(mid);
        (d, ev, pending, offer.to_sdp_string(), heard)
    }

    async fn wait_for(
        ev: &mut mpsc::UnboundedReceiver<MediaEvent>,
        secs: u64,
        want: impl Fn(&MediaEvent) -> bool,
    ) -> MediaEvent {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
        loop {
            match tokio::time::timeout_at(deadline, ev.recv()).await {
                Ok(Some(e)) if want(&e) => return e,
                Ok(Some(_)) => {}
                other => panic!("expected event not seen: {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn loopback_call_negotiates_opus_and_carries_audio_both_ways() {
        let (mut ph, mut ph_ev, pending, offer, heard) = phone().await;
        let pod = answer_offer(MediaParams {
            offer_sdp: offer,
            stun: vec![],
            host_ips: Some(vec!["127.0.0.1".parse().unwrap()]),
            no_media: Duration::from_secs(30),
            vad_threshold: 450.0,
        })
        .await
        .unwrap();
        let MediaLink {
            answer_sdp,
            local_candidates,
            ctl: pod_ctl,
            events: mut pod_ev,
        } = pod;
        assert!(answer_sdp.contains("opus/48000/2"), "{answer_sdp}");
        ph.rtc
            .sdp_api()
            .accept_answer(
                pending,
                str0m::change::SdpAnswer::from_sdp_string(&answer_sdp).unwrap(),
            )
            .unwrap();
        ph.drain().unwrap();
        let (ph_ctl, ph_rx) = mpsc::unbounded_channel();
        tokio::spawn(ph.run(ph_rx));
        // Trickle: the pod's candidates arrive separately, as with m.call.candidates.
        for c in &local_candidates {
            ph_ctl.send(MediaCtl::RemoteCandidate(c.clone())).unwrap();
        }
        wait_for(&mut pod_ev, 10, |e| *e == MediaEvent::Connected).await;
        wait_for(&mut ph_ev, 10, |e| *e == MediaEvent::Connected).await;

        // The phone "speaks" a 440 Hz tone for 1 s; the pod hears it as one utterance at 16 kHz.
        ph_ctl
            .send(MediaCtl::Play {
                rate: 16_000,
                pcm: sine(16_000, 440.0, 1.0, 9_000.0),
            })
            .unwrap();
        let MediaEvent::Utterance(u) =
            wait_for(&mut pod_ev, 10, |e| matches!(e, MediaEvent::Utterance(_))).await
        else {
            unreachable!()
        };
        assert!(
            u.len() > 12_000 && u.len() < 40_000,
            "utterance of {} samples",
            u.len()
        );
        let loud: Vec<i16> = u
            .chunks(160)
            .filter(|c| rms(c) > 2_000.0)
            .flatten()
            .copied()
            .collect();
        assert!(loud.len() > 12_000, "only {} loud samples", loud.len());
        assert!(
            tone_share(&loud, 16_000, 440.0) > 0.8,
            "the pod heard something else (share {})",
            tone_share(&loud, 16_000, 440.0)
        );

        // The pod "answers" with a 1 kHz tone at the TTS rate; the phone receives it.
        pod_ctl
            .send(MediaCtl::Play {
                rate: 24_000,
                pcm: sine(24_000, 1000.0, 1.0, 9_000.0),
            })
            .unwrap();
        tokio::time::sleep(Duration::from_millis(1600)).await;
        let got = heard.lock().unwrap().clone();
        let loud: Vec<i16> = got
            .chunks(960)
            .filter(|c| rms(c) > 2_000.0)
            .flatten()
            .copied()
            .collect();
        assert!(
            loud.len() > 30_000,
            "the phone got {} loud samples of {}",
            loud.len(),
            got.len()
        );
        assert!(
            tone_share(&loud, RATE, 1000.0) > 0.8,
            "tone share {}",
            tone_share(&loud, RATE, 1000.0)
        );

        // Hang up: the phone's end closes, the pod reports the end.
        ph_ctl.send(MediaCtl::Stop).unwrap();
        let e = wait_for(&mut pod_ev, 10, |e| matches!(e, MediaEvent::Ended(_))).await;
        assert!(matches!(e, MediaEvent::Ended(_)));
        let _ = pod_ctl.send(MediaCtl::Stop);
    }

    #[tokio::test]
    async fn silence_from_the_caller_ends_the_media() {
        let (mut ph, _ph_ev, pending, offer, _heard) = phone().await;
        let pod = answer_offer(MediaParams {
            offer_sdp: offer,
            stun: vec![],
            host_ips: Some(vec!["127.0.0.1".parse().unwrap()]),
            no_media: Duration::from_secs(1),
            vad_threshold: 450.0,
        })
        .await
        .unwrap();
        ph.rtc
            .sdp_api()
            .accept_answer(
                pending,
                str0m::change::SdpAnswer::from_sdp_string(&pod.answer_sdp).unwrap(),
            )
            .unwrap();
        ph.drain().unwrap();
        let (_ph_ctl, ph_rx) = mpsc::unbounded_channel();
        let phone_task = tokio::spawn(ph.run(ph_rx));
        let mut ev = pod.events;
        wait_for(&mut ev, 10, |e| *e == MediaEvent::Connected).await;
        // The phone vanishes without a goodbye (network gone): no packets at all any more.
        phone_task.abort();
        let e = wait_for(&mut ev, 10, |e| matches!(e, MediaEvent::Ended(_))).await;
        assert_eq!(e, MediaEvent::Ended("no audio from the caller".into()));
        let _ = pod.ctl.send(MediaCtl::Stop);
    }
}
