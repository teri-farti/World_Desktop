use crate::Decoder;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io};
use wd_protocol::AudioProfile;

#[derive(Debug, Serialize, Deserialize)]
pub struct Packet {
    pub seq: u64,
    pub pts_us: u64,
    pub opus: Vec<u8>,
}
#[derive(Default, Debug, Clone, Copy, Serialize)]
pub struct Metrics {
    pub buffer_us: u32,
    pub target_us: u32,
    pub jitter_us: u32,
    pub lost: u64,
    pub late: u64,
    pub played: u64,
    pub opus_kbps: f32,
    pub drift_ppm: i32,
    pub av_us: i32,
    pub device_us: u32,
}

/// Fractional position and the last interleaved sample survive packet boundaries.
#[derive(Default)]
struct Resampler {
    last: [f32; 8],
    phase: f64,
    ppm: f64,
}
impl Resampler {
    fn process(&mut self, pcm: &[f32], ch: usize, desired: f64, out: &mut Vec<f32>) {
        self.ppm += (desired.clamp(-5000., 5000.) - self.ppm) * 0.04;
        out.clear();
        let frames = pcm.len() / ch;
        while self.phase < frames as f64 {
            let frame = self.phase as usize;
            let f = (self.phase - frame as f64) as f32;
            for (c, &last) in self.last[..ch].iter().enumerate() {
                let i = frame * ch + c;
                let a = if frame == 0 { last } else { pcm[i - ch] };
                out.push(a + (pcm[i] - a) * f);
            }
            self.phase += 1.0 + self.ppm * 1e-6;
        }
        self.phase -= frames as f64;
        self.last[..ch].copy_from_slice(&pcm[pcm.len() - ch..]);
    }
}

pub struct Playout {
    decoder: Decoder,
    profile: AudioProfile,
    queue: BTreeMap<u64, Packet>,
    next: Option<u64>,
    latest: Option<(u64, u64, u64)>,
    due: u64,
    pcm: Vec<f32>,
    output: Vec<f32>,
    resampler: Resampler,
    metrics: Metrics,
    fade: bool,
    missing: u32,
}
impl Playout {
    pub fn new(profile: AudioProfile) -> io::Result<Self> {
        let len = profile.samples() * profile.channels as usize;
        Ok(Self {
            decoder: Decoder::new(&profile)?,
            pcm: vec![0.; len],
            output: Vec::with_capacity(len + 32),
            queue: BTreeMap::new(),
            next: None,
            latest: None,
            due: 0,
            resampler: Default::default(),
            fade: true,
            missing: 0,
            metrics: Metrics {
                target_us: profile.frame_us as u32 * 2,
                ..Default::default()
            },
            profile,
        })
    }
    pub fn metrics(&self) -> Metrics {
        self.metrics
    }
    pub fn push(&mut self, packet: Packet, now: u64) {
        let s = packet.seq;
        if packet.opus.is_empty()
            || packet.opus.len() > 1080
            || s > i64::MAX as u64
            || packet.pts_us > i64::MAX as u64
            || self.queue.contains_key(&s)
        {
            return;
        }
        let us = self.profile.frame_us as u64;
        if let Some((prev, pts, arrival)) = self.latest {
            if s > prev
                && (s - prev > 64
                    || now.saturating_sub(arrival) > 200_000
                    || (self.profile.channels == 1
                        && self.queue.is_empty()
                        && self.missing >= 3
                        && self.next.is_some_and(|n| s < n)
                        && now.saturating_sub(arrival) > us * 3))
            {
                self.queue.clear();
                self.next = None;
                self.latest = None;
                self.missing = 0;
                self.fade = true;
            } else if s > prev {
                let d = now
                    .saturating_sub(arrival)
                    .abs_diff(packet.pts_us.saturating_sub(pts))
                    .min(80000);
                let m = &mut self.metrics;
                m.jitter_us = (m.jitter_us * 15 + d as u32) / 16;
                m.target_us = (us as u32 * 2 + 3 * m.jitter_us).min(50000);
            }
        }
        if self.next.is_some_and(|n| s < n) {
            self.metrics.late += 1;
            // A dry speaker queue advances on concealment, even if a TCP
            // burst is still in transit. Resume on the first *new* packet
            // instead of discarding a whole run one deadline behind. Keep
            // the device clock running. Never replay reordered or duplicate
            // packets, or rewind the microphone's FEC sequence.
            if self.profile.channels == 1
                || self.missing == 0
                || !self.queue.is_empty()
                || !self.latest.is_some_and(|(prev, _, _)| s > prev)
            {
                return;
            }
            self.next = Some(s);
            self.fade = true;
        }
        if self.latest.is_none() {
            self.due = now + self.metrics.target_us as u64
        }
        if self.latest.is_none_or(|(prev, _, _)| s > prev) {
            self.latest = Some((s, packet.pts_us, now))
        }
        self.queue.insert(s, packet);
        if self.queue.len() > 64 {
            self.queue.pop_first();
        }
    }

    /// The video clock is extrapolated by the caller. Never stall presentation.
    pub fn pull(&mut self, now: u64, video: Option<u64>, device_us: u32) -> Option<&[f32]> {
        let (_, _, last) = self.latest?;
        if now < self.due {
            return None;
        }
        let step = self.profile.frame_us as u64;
        let mut seq = self
            .next
            .or_else(|| self.queue.first_key_value().map(|(s, _)| *s))?;
        let m = &mut self.metrics;
        let depth = self.queue.len() as u64 * step;
        if now.saturating_sub(self.due) > 50000 || depth > m.target_us as u64 + 40000 {
            let keep = (m.target_us as u64 / step).max(1) as usize;
            while self.queue.len() > keep {
                self.queue.pop_first();
                m.late += 1;
            }
            seq = self.queue.first_key_value().map_or(seq, |(s, _)| *s);
            self.due = now;
            self.fade = true;
        }
        if self.queue.is_empty() && now.saturating_sub(last) > 80000 {
            self.next = None;
            self.latest = None;
            self.fade = true;
            return None;
        }
        m.buffer_us = self.queue.len() as u32 * step as u32;
        m.device_us = device_us;
        m.played += 1;
        let pkt = self.queue.remove(&seq);
        let mut good = false;
        if let Some(p) = pkt {
            m.av_us = video.map_or(0, |v| {
                (p.pts_us as i128 - v as i128 - device_us as i128).clamp(-500000, 500000) as i32
            });
            let rate = p.opus.len() as f32 * 8000. / step as f32;
            m.opus_kbps += (rate - m.opus_kbps) * 0.08;
            good = self.decoder.decode(&p.opus, false, &mut self.pcm).is_ok();
        }
        if !good {
            m.lost += 1;
            self.missing += 1;
            let fec = self.profile.channels == 1
                && step == 10000
                && self
                    .queue
                    .get(&(seq + 1))
                    .is_some_and(|n| self.decoder.decode(&n.opus, true, &mut self.pcm).is_ok());
            if !fec && self.decoder.decode(&[], false, &mut self.pcm).is_err() {
                self.pcm.fill(0.)
            }
        } else {
            self.fade |= self.missing > 2;
            self.missing = 0;
        }
        let ch = self.profile.channels as usize;
        if self.fade {
            for (i, f) in self.pcm.chunks_exact_mut(ch).take(48).enumerate() {
                for (s, &prev) in f.iter_mut().zip(&self.resampler.last) {
                    *s = prev + (*s - prev) * (i as f32 / 48.);
                }
            }
            self.fade = false;
        }
        let drift = (m.buffer_us as f64 - m.target_us as f64) * 0.25
            - (m.av_us as f64 * 0.04).clamp(-1500., 1500.);
        self.resampler
            .process(&self.pcm, ch, drift, &mut self.output);
        m.drift_ppm = self.resampler.ppm as i32;
        self.next = Some(seq + 1);
        self.due += (self.output.len() / ch) as u64 * 1000 / 48;
        Some(&self.output)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reorder_loss_late_and_burst() {
        let p = AudioProfile::default();
        let mut e = crate::Encoder::new(&p).unwrap();
        let mut b = Playout::new(p).unwrap();
        let mut packet = |seq| Packet {
            seq,
            pts_us: seq * 5000,
            opus: e.encode(&[0.1; 480]).unwrap(),
        };
        b.push(packet(1), 0);
        b.push(packet(3), 5300);
        b.push(packet(2), 7600);
        assert!(b.pull(9999, None, 0).is_none());
        for t in [10000, 15100, 20200, 25300] {
            assert!(b.pull(t, None, 0).unwrap().iter().all(|v| v.is_finite()));
        }
        assert_eq!(b.metrics.lost, 1);
        b.push(packet(4), 26000);
        assert_eq!(b.metrics.late, 1);
        assert!(b.metrics.target_us > 10000);
        for i in 5..120 {
            b.push(packet(i), 27000);
        }
        assert!(b.queue.len() <= 64);
        b.pull(41000, Some(30000), 0);
        assert!(b.metrics.buffer_us <= 50000);
    }
    #[test]
    fn speaker_recovers_from_a_late_tcp_burst_without_replaying_old_packets() {
        let p = AudioProfile::default();
        let mut e = crate::Encoder::new(&p).unwrap();
        let mut b = Playout::new(p).unwrap();
        let mut packet = |seq| Packet {
            seq,
            pts_us: seq * 5000,
            opus: e.encode(&[0.1; 480]).unwrap(),
        };
        b.push(packet(0), 0);
        b.push(packet(1), 5000);
        for t in [10_000, 15_100, 20_200, 25_300] {
            assert!(b.pull(t, None, 0).is_some());
        }
        assert_eq!(b.metrics.lost, 2);
        b.push(packet(1), 26_000);
        assert!(b.queue.is_empty());
        for seq in 2..6 {
            b.push(packet(seq), 26_000);
        }
        for t in [30_400, 35_500, 40_600, 45_700] {
            assert!(b.pull(t, None, 0).is_some());
        }
        assert_eq!(b.metrics.lost, 2);
        assert_eq!(b.next, Some(6));
    }

    #[test]
    fn minute_of_batched_stereo_recovers_from_periodic_tcp_delays() {
        let p = AudioProfile::default();
        let mut e = crate::Encoder::new(&p).unwrap();
        let opus = e.encode(&[0.1; 480]).unwrap();
        let mut b = Playout::new(p).unwrap();
        // Ten-millisecond audio callbacks. Once every 100 ms hold all
        // packets for 25 ms, then deliver them in order at the same tick.
        let mut seq = 0;
        for ms in 0..60_000 {
            let now = ms * 1000;
            if !(50..75).contains(&(ms % 100)) {
                while (seq / 2) * 10_000 <= now {
                    b.push(
                        Packet {
                            seq,
                            pts_us: seq * 5000,
                            opus: opus.clone(),
                        },
                        now,
                    );
                    seq += 1;
                }
            }
            if let Some(pcm) = b.pull(now, None, 0) {
                assert!(pcm.iter().all(|v| v.is_finite()));
            }
        }
        let metrics = b.metrics();
        println!("60s stereo: {metrics:?}");
        assert!(metrics.played > 11_950);
        assert!(metrics.lost < 12);
        assert!(metrics.buffer_us <= 50_000);
    }

    #[test]
    fn voice_uses_lookahead_and_plays_the_following_packet_once() {
        let p = AudioProfile {
            frame_us: 10000,
            ..Default::default()
        }
        .voice();
        let mut e = crate::Encoder::new(&p).unwrap();
        let mut b = Playout::new(p).unwrap();
        for seq in 0..=2 {
            let opus = e.encode(&[0.1; 480]).unwrap();
            if seq != 1 {
                b.push(
                    Packet {
                        seq,
                        pts_us: seq * 10000,
                        opus,
                    },
                    seq * 10000,
                );
            }
        }
        for t in [20000, 30100, 40200] {
            assert!(b
                .pull(t, Some(t), 1000)
                .unwrap()
                .iter()
                .all(|v| v.is_finite()));
        }
        assert_eq!(b.metrics.lost, 1);
        assert_eq!(b.metrics.played, 3);
        assert!(b.queue.is_empty());
        assert_eq!(b.metrics.av_us, -21200);
        for t in [50300, 60400, 70500] {
            b.pull(t, None, 0);
        }
        b.push(
            Packet {
                seq: 3,
                pts_us: 80000,
                opus: e.encode(&[0.1; 480]).unwrap(),
            },
            80000,
        );
        assert!(b.pull(81000, None, 0).is_none());
        assert!(b.pull(103000, None, 0).is_some());
        assert_eq!(b.next, Some(4));
    }
    #[test]
    fn drift_is_smooth_across_frames() {
        let mut r = Resampler::default();
        let mut out = vec![];
        let mut frames = 0;
        for i in 0..400 {
            r.process(&[0.5; 480], 2, 10000., &mut out);
            if i == 0 {
                assert_eq!(r.ppm, 200.)
            }
            if i > 0 {
                assert!(out.iter().all(|s| *s == 0.5))
            }
            frames += out.len() / 2;
        }
        assert!((95500..95650).contains(&frames));
    }
}
