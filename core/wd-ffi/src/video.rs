//! One capture thread per active stream. The thread owns its native resources
//! for their entire lifetime. Only one frame can be in production or in transit.
use super::{error, ResultOf};
use std::{
    sync::mpsc::{sync_channel, SyncSender},
    thread,
    time::{Duration, Instant},
};
use tokio::sync::oneshot;
use wd_protocol::{Telemetry, VideoProfile};
use wd_session::{Message, Peer};

type Pipeline = wd_session::Pipeline<wd_capture::Desktop>;
type Network = Option<(u32, u32, u16)>;

pub(super) struct Encoded {
    pub frame: wd_codec::AccessUnit,
    pub profile: VideoProfile,
    pub stats: Telemetry,
    pub pts: Instant,
    pub encoder: wd_codec::Backend,
    pub loss: Option<u16>,
}

pub(super) enum Event {
    Command(Message),
    Video(Encoded),
}

struct Job {
    network: Network,
    tcp_rtt: u32,
    idr: bool,
    reply: oneshot::Sender<ResultOf<Encoded>>,
}

fn encode(p: &mut Pipeline, job: &Job) -> ResultOf<Encoded> {
    if job.idr {
        p.codec.request_idr();
    }
    let profile = p.abr.profile();
    let sample = job.network.unwrap_or((job.tcp_rtt, 0, 0));
    let (frame, stats, pts) = p.timed_unit(sample).map_err(error)?;
    Ok(Encoded {
        frame,
        stats,
        pts,
        profile,
        encoder: p.codec.active_backend(),
        loss: job.network.map(|v| v.2),
    })
}

struct PendingWrite {
    done: oneshot::Receiver<std::io::Result<()>>,
    deadline: tokio::time::Instant,
    ping: Option<u64>,
}

pub(super) struct Requests {
    pending: u8,
    limit: u8,
    idr: bool,
    pub(super) due: Instant,
    started: Instant,
    worker: Option<SyncSender<Job>>,
    result: Option<oneshot::Receiver<ResultOf<Encoded>>>,
    writing: Option<PendingWrite>,
    deferred: Option<Message>,
    previous_rtt: Option<u32>,
    tcp_rtt: u32,
}

impl Default for Requests {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            pending: 0,
            limit: super::LEGACY_WINDOW,
            idr: false,
            due: now,
            started: now,
            worker: None,
            result: None,
            writing: None,
            deferred: None,
            previous_rtt: None,
            tcp_rtt: 0,
        }
    }
}

impl Requests {
    pub fn pong(&mut self, nonce: u64) -> u64 {
        self.feedback(nonce);
        let reply = super::window_reply(nonce);
        if reply != nonce {
            self.limit = super::WAN_WINDOW;
        }
        reply
    }

    pub fn feedback(&mut self, nonce: u64) {
        let rtt = ((nonce >> 32) & 0xFF_FFFF) as u32;
        if nonce >> 56 != super::RTT_TAG || !(1..=10_000_000).contains(&rtt) {
            return;
        }
        // Move only when two readings agree on the direction. An isolated
        // fast Pong must not lower the ABR baseline so much that normal RTT
        // looks like a queue. After a consumed spike, start at the lower end.
        let previous = self.previous_rtt.replace(rtt).unwrap_or(rtt);
        self.tcp_rtt = self.tcp_rtt.clamp(previous.min(rtt), previous.max(rtt));
    }

    fn consume_tcp_spike(&mut self, stats: &Telemetry) {
        // A congestion decision restarts FFmpeg. Don't apply that same
        // heartbeat again if the next one is delayed by several frame periods.
        // Keep a different sample that arrived while this job was running.
        if stats.reason == wd_protocol::AbrReason::RttSpike && self.tcp_rtt == stats.rtt_us {
            self.tcp_rtt = 0;
        }
    }

    pub fn running(&self) -> bool {
        self.worker.is_some()
    }

    pub fn start(
        &mut self,
        init: impl FnOnce() -> ResultOf<Pipeline> + Send + 'static,
    ) -> ResultOf<()> {
        let (worker, requests) = sync_channel::<Job>(1);
        thread::Builder::new()
            .name("wd-capture".into())
            .spawn(move || {
                let Ok(mut job) = requests.recv() else { return };
                if job.reply.is_closed() {
                    return;
                }
                let mut pipeline = match init() {
                    Ok(p) => p,
                    Err(e) => {
                        let _ = job.reply.send(Err(e));
                        return;
                    }
                };
                loop {
                    if job.reply.is_closed() {
                        break;
                    }
                    let result = encode(&mut pipeline, &job);
                    let failed = result.is_err();
                    if job.reply.send(result).is_err() || failed {
                        break;
                    }
                    let Ok(next) = requests.recv() else { break };
                    job = next;
                }
            })
            .map_err(error)?;
        self.worker = Some(worker);
        Ok(())
    }

    pub fn submit(&mut self, network: Network, idr: bool) -> ResultOf<()> {
        self.started = Instant::now();
        let (reply, result) = oneshot::channel();
        self.worker
            .as_ref()
            .ok_or("Capture unavailable")?
            .try_send(Job {
                network,
                tcp_rtt: self.tcp_rtt,
                idr,
                reply,
            })
            .map_err(error)?;
        self.result = Some(result);
        Ok(())
    }

    pub fn track_write(&mut self, done: oneshot::Receiver<std::io::Result<()>>) {
        debug_assert!(self.writing.is_none() && self.result.is_none());
        self.writing = Some(PendingWrite {
            done,
            deadline: tokio::time::Instant::now() + Duration::from_secs(5),
            ping: None,
        });
    }

    // Mux delivers whole records. Never cancel a partially consumed upload.
    pub async fn next(&mut self, peer: &mut Peer<wd_net::Mux>) -> ResultOf<Event> {
        loop {
            let writing = self.writing.is_some();
            if !writing {
                if let Some(message) = self.deferred.take() {
                    return Ok(Event::Command(message));
                }
            }
            let busy = self.result.is_some();
            let due = self.due;
            tokio::select! {
                biased;
                // Only the completion receiver is polled here. The writer owns
                // the stream and continues even when input wins the select.
                result = async {
                    let write = self.writing.as_mut().unwrap();
                    tokio::time::timeout_at(write.deadline, &mut write.done).await
                }, if writing => {
                    let write = self.writing.take().unwrap();
                    result.map_err(error)?.map_err(error)?.map_err(error)?;
                    if let Some(n) = write.ping {
                        return Ok(Event::Command(Message::Ping(n)));
                    }
                }
                ready = async { self.result.as_mut().unwrap().await }, if busy => {
                    self.result = None;
                    let encoded = ready.map_err(error)??;
                    if encoded.loss.is_none() {
                        self.consume_tcp_spike(&encoded.stats);
                    }
                    // Compensate for timer rounding without accumulating catch-up work.
                    let period = Duration::from_secs_f64(1.0 / encoded.profile.fps as f64);
                    self.due = if self.started.duration_since(due) < period / 2 {
                        due + period
                    } else {
                        self.started + period
                    };
                    return Ok(Event::Video(encoded));
                }
                _ = async {
                    if due > Instant::now() { tokio::time::sleep_until(due.into()).await; }
                }, if !busy && !writing && self.pending > 0 => {
                    self.pending -= 1;
                    let idr = std::mem::take(&mut self.idr);
                    return Ok(Event::Command(if idr { Message::RequestIdr } else { Message::NextFrame }));
                }
                message = peer.read(), if self.deferred.is_none() => match message.map_err(error)? {
                    request @ (Message::NextFrame | Message::RequestIdr) => {
                        if self.pending + u8::from(busy) >= self.limit {
                            return Err("Too many frame requests".into());
                        }
                        self.pending += 1;
                        self.idr |= matches!(request, Message::RequestIdr);
                    }
                    // A synchronous Pong would wait behind this same video.
                    // The client has at most one outstanding heartbeat.
                    Message::Ping(n) if writing && self.writing.as_ref().unwrap().ping.is_none() => {
                        self.writing.as_mut().unwrap().ping = Some(n);
                    }
                    input @ (Message::Input(_) | Message::Disconnect) => return Ok(Event::Command(input)),
                    // Keep upload blocks and any other ordered operations intact.
                    other if writing => self.deferred = Some(other),
                    other => return Ok(Event::Command(other)),
                }
            }
        }
    }
}

#[test]
fn delayed_heartbeat_cannot_repeatedly_restart_encoder() {
    use wd_net::AdaptiveBitrate;
    use wd_protocol::AbrReason;
    let mut video = Requests::default();
    let mut abr = wd_net::Abr::new(VideoProfile {
        width: 1920,
        height: 1080,
        fps: 60,
        max_kbps: 6000,
        adaptive: true,
        codec: wd_protocol::Codec::H264,
    })
    .unwrap();
    let mut stats = Telemetry {
        frame: 0,
        capture_us: 0,
        encode_us: 6000,
        rtt_us: 0,
        jitter_us: 0,
        decode_us: 0,
        render_us: 0,
        bitrate_kbps: 6000,
        reason: AbrReason::Stable,
    };
    for (sample, expected) in [
        (40_000, 6000),
        (140_000, 6000),
        (140_000, 4800),
        (140_000, 3840),
    ] {
        video.feedback(super::heartbeat(stats.frame, sample));
        for _ in 0..24 {
            stats.frame += 1;
            stats.rtt_us = video.tcp_rtt;
            stats.reason = abr.update(&stats, 0).reason;
            video.consume_tcp_spike(&stats);
        }
        assert_eq!(abr.profile().max_kbps, expected);
    }
}

#[test]
fn tcp_feedback_ignores_legacy_nonces_and_isolated_spikes() {
    let mut video = Requests::default();
    video.feedback(1_800_000_000_000);
    assert_eq!(video.tcp_rtt, 0);
    for (sample, expected) in [
        (12_000, 12_000),
        (500_000, 12_000),
        (11_000, 12_000),
        (98_000, 12_000),
        (95_000, 95_000),
        (60_000, 95_000),
        (60_000, 60_000),
        (24_000, 60_000),
        (84_000, 60_000),
        (60_000, 60_000),
        (24_000, 60_000),
        (23_000, 24_000),
    ] {
        video.feedback(super::heartbeat(1_800_000_000_000, sample));
        assert_eq!(video.tcp_rtt, expected);
    }
}
