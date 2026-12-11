//! Tests of `matrix_call`.

use super::driver::{bind_sockets, AudioIn, Driver};
use super::factory::answer_offer;
use super::stun::STUN_MAGIC;
use super::*;
use crate::services::matrix::{MediaCtl, MediaEvent, MediaLink, MediaParams};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use str0m::change::SdpPendingOffer;
use str0m::media::MediaKind;
use str0m::Candidate;
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

fn sine(rate: u32, hz: f32, secs: f32, amp: f32) -> Vec<i16> {
    (0..(rate as f32 * secs) as usize)
        .map(|i| ((2.0 * std::f32::consts::PI * hz * i as f32 / rate as f32).sin() * amp) as i16)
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
    let mut enc = opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip).unwrap();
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
            if let Some(r) = fake_stun_response(&buf[..n], "203.0.113.7:40000".parse().unwrap()) {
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
        a.contains("a=mid:0") && a.contains("a=fingerprint:sha-256") && a.contains("a=ice-ufrag:"),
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
