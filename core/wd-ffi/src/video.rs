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

pub(super) struct Requests {
    pending: u8,
    idr: bool,
    pub(super) due: Instant,
    started: Instant,
    worker: Option<SyncSender<Job>>,
    result: Option<oneshot::Receiver<ResultOf<Encoded>>>,
    previous_rtt: Option<u32>,
    tcp_rtt: u32,
}

impl Default for Requests {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            pending: 0,
            idr: false,
            due: now,
            started: now,
            worker: None,
            result: None,
            previous_rtt: None,
            tcp_rtt: 0,
        }
    }
}

impl Requests {
    pub fn feedback(&mut self, nonce: u64) {
        let rtt = ((nonce >> 32) & 0xFF_FFFF) as u32;
        if nonce >> 56 != super::RTT_TAG || !(1..=10_000_000).contains(&rtt) {
            return;
        }
        // A single slow Pong must not be interpreted by per-frame ABR
        // as a sustained queue. React to two elevated samples in a row.
        self.tcp_rtt = self.previous_rtt.replace(rtt).unwrap_or(rtt).min(rtt);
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

    // Mux delivers whole records. Never cancel a partially consumed upload.
    pub async fn next(&mut self, peer: &mut Peer<wd_net::Mux>) -> ResultOf<Event> {
        loop {
            let busy = self.result.is_some();
            let due = self.due;
            tokio::select! {
                biased;
                ready = async { self.result.as_mut().unwrap().await }, if busy => {
                    self.result = None;
                    let encoded = ready.map_err(error)??;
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
                }, if !busy && self.pending > 0 => {
                    self.pending -= 1;
                    let idr = std::mem::take(&mut self.idr);
                    return Ok(Event::Command(if idr { Message::RequestIdr } else { Message::NextFrame }));
                }
                message = peer.read() => match message.map_err(error)? {
                    request @ (Message::NextFrame | Message::RequestIdr) => {
                        if self.pending + u8::from(busy) >= 3 {
                            return Err("Too many frame requests".into());
                        }
                        self.pending += 1;
                        self.idr |= matches!(request, Message::RequestIdr);
                    }
                    other => return Ok(Event::Command(other)),
                }
            }
        }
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
        (11_000, 11_000),
        (98_000, 11_000),
        (95_000, 95_000),
    ] {
        video.feedback(super::heartbeat(1_800_000_000_000, sample));
        assert_eq!(video.tcp_rtt, expected);
    }
}
