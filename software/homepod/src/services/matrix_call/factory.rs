//! `Str0mFactory`: answers a call offer with str0m and starts the driver.

use super::driver::{bind_sockets, AudioIn, Driver};
use super::resample::Resampler;
use super::stun::{discover_public, local_ipv4s};
use super::RATE;
use crate::services::matrix::{Fut, MediaFactory, MediaLink, MediaParams};
use crate::voice::mic::VadRecorder;
use anyhow::Result;
use str0m::change::SdpOffer;
use str0m::media::{MediaKind, Mid};
use str0m::Candidate;
use tokio::sync::mpsc;

/// Answers a call offer with str0m and runs the media until the call ends.
pub struct Str0mFactory;

impl MediaFactory for Str0mFactory {
    fn start(&self, p: MediaParams) -> Fut<Result<MediaLink>> {
        Box::pin(answer_offer(p))
    }
}

pub(super) async fn answer_offer(p: MediaParams) -> Result<MediaLink> {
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
    let mid = Mid::from(crate::services::matrix::audio_mid(&p.offer_sdp).as_str());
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
