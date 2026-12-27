use crate::{AudioMixer, Device, Port};
use rtrb::{Consumer, Producer, RingBuffer};
use std::{
    io,
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        Arc, LazyLock, Mutex,
    },
    thread,
    time::Duration,
};
use wd_protocol::SessionId;

struct Track {
    id: SessionId,
    pcm: Consumer<f32>,
    ch: usize,
    gain: f32,
    last: [f32; 8],
    primed: bool,
    level: Arc<AtomicU32>,
    failed: Arc<AtomicBool>,
}
pub struct Playback {
    pcm: Producer<f32>,
    channels: usize,
    level: Arc<AtomicU32>,
    failed: Arc<AtomicBool>,
}
impl Playback {
    pub fn level(&self, gain: f32) {
        let gain = if gain.is_finite() {
            gain.clamp(0., 1.)
        } else {
            0.
        };
        self.level.store(gain.to_bits(), Relaxed)
    }
    pub fn write(&mut self, samples: &[f32]) -> io::Result<()> {
        if self.failed.load(Relaxed) {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        if !samples.len().is_multiple_of(self.channels) || samples.iter().any(|s| !s.is_finite()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if self.pcm.slots() >= samples.len() {
            let _ = self.pcm.push_partial_slice(samples);
        }
        Ok(())
    }
}
#[derive(Default)]
struct Mixer {
    tracks: Vec<Track>,
    references: Vec<Producer<f32>>,
    active: Option<SessionId>,
    mix_all: bool,
    channels: usize,
}
impl Mixer {
    fn add(&mut self, id: SessionId, ch: usize) -> Playback {
        let (tx, pcm) = RingBuffer::new(1920 * ch);
        let level = Arc::new(AtomicU32::new(0));
        let failed = Arc::new(AtomicBool::new(false));
        self.tracks.push(Track {
            id,
            pcm,
            ch,
            level: level.clone(),
            gain: 0.,
            last: [0.; 8],
            primed: false,
            failed: failed.clone(),
        });
        Playback {
            pcm: tx,
            channels: ch,
            level,
            failed,
        }
    }
}
impl AudioMixer for Mixer {
    fn mix(&mut self, out: &mut [f32]) {
        out.fill(0.);
        for t in &mut self.tracks {
            let target = if self.mix_all || Some(t.id) == self.active {
                f32::from_bits(t.level.load(Relaxed))
            } else {
                0.
            };
            // On a dry ring, fade the tail and rebuild one device quantum
            // before ramping back in. Other tracks keep playing.
            if !t.primed && t.pcm.slots() >= t.ch * 120 {
                t.primed = true;
            }
            for frame in out.chunks_exact_mut(self.channels) {
                if !t.primed || t.pcm.slots() < t.ch {
                    t.primed = false;
                    t.gain = 0.;
                    for (dst, s) in frame[..t.ch].iter_mut().zip(&mut t.last) {
                        *s *= 0.94;
                        *dst += *s;
                    }
                    continue;
                }
                t.gain += (target - t.gain).clamp(-1. / 120., 1. / 120.);
                for (dst, s) in frame[..t.ch].iter_mut().zip(&mut t.last) {
                    *s = t.pcm.pop().unwrap_or_default() * t.gain;
                    *dst += *s;
                }
            }
        }
        self.references.retain(|tx| !tx.is_abandoned());
        for f in out.chunks_exact_mut(self.channels) {
            for s in &mut *f {
                *s = s.clamp(-1., 1.)
            }
            let reference = (f[0] + f[1]) * 0.5;
            for tx in &mut self.references {
                let _ = tx.push(reference);
            }
        }
    }
}
static MIX: LazyLock<Mutex<Mixer>> = LazyLock::new(Default::default);
/// Echo reference follows the entire speaker mix, including other sessions
/// when this client has only a microphone grant.
pub fn reference() -> io::Result<Consumer<f32>> {
    let (tx, rx) = RingBuffer::new(1920);
    let mut m = MIX.lock().map_err(|_| io::ErrorKind::BrokenPipe)?;
    m.references.retain(|tap| !tap.is_abandoned());
    m.references.push(tx);
    Ok(rx)
}
pub fn select(id: SessionId, mix_all: bool) {
    if let Ok(mut m) = MIX.lock() {
        m.active = Some(id);
        m.mix_all = mix_all
    }
}
pub fn playback(id: SessionId, ch: u8) -> io::Result<Playback> {
    if !matches!(ch, 2 | 6 | 8) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut m = MIX.lock().map_err(|_| io::ErrorKind::BrokenPipe)?;
    if m.tracks.is_empty() {
        thread::Builder::new()
            .name("wd-mixer".into())
            .spawn(output)?;
    }
    Ok(m.add(id, ch.into()))
}
// Only this non-real-time producer owns the output device. The native
// callback sees a fixed ring even while sessions join and leave.
fn output() {
    let mut stream = None;
    let mut buf = [0.; 120 * 8];
    let mut channels = 0;
    let mut route = 0;
    loop {
        let Ok(mut m) = MIX.lock() else { break };
        m.tracks.retain(|t| !t.pcm.is_abandoned());
        let Some(n) = m.tracks.iter().map(|t| t.ch).max() else {
            break;
        };
        let generation = ROUTE.load(Relaxed);
        if n != channels || generation != route {
            channels = n;
            route = generation;
            m.channels = n;
            drop(m);
            drop(stream.take());
            stream = Device::open(Port::Speakers, n as u8).ok();
            continue;
        }
        if let Some(device) = stream.as_mut() {
            let samples = 120 * n;
            // Reserve enough for a native device period plus one quantum.
            #[cfg(windows)]
            let ahead = {
                let period = device.native.period();
                DEVICE_US.store((period as u32 + 120) * 1000 / 48, Relaxed);
                period.div_ceil(120)
            };
            #[cfg(not(windows))]
            let ahead = 2;
            while device.output.slots() >= 1440 * n - ahead * samples {
                m.mix(&mut buf[..samples]);
                if !FOCUS.load(Relaxed) {
                    buf.fill(0.)
                }
                let _ = device.output.push_partial_slice(&buf[..samples]);
            }
            drop(m);
            if device.tick().is_err() {
                channels = 0;
            }
        } else {
            for t in &m.tracks {
                t.failed.store(true, Relaxed)
            }
            drop(m);
        }
        thread::sleep(Duration::from_micros(750));
    }
}
static ROUTE: AtomicU32 = AtomicU32::new(0);
pub fn route_generation() -> u32 {
    ROUTE.load(Relaxed)
}
pub static FOCUS: AtomicBool = AtomicBool::new(!cfg!(target_os = "android"));
pub static DEVICE_US: AtomicU32 = AtomicU32::new(10000);
pub fn focus(on: bool, delay_us: u32, reopen: bool) {
    DEVICE_US.store(delay_us.min(500000), Relaxed);
    FOCUS.store(on, Relaxed);
    if reopen {
        ROUTE.fetch_add(1, Relaxed);
    }
}
#[test]
fn four_tracks_keep_channels_aligned_during_underflow_and_recovery() {
    let mut m = Mixer {
        channels: 2,
        mix_all: true,
        ..Default::default()
    };
    let mut tracks = [1, 2, 3, 4].map(|id| m.add(SessionId([id; 16]), 2));
    for track in &tracks {
        track.level(1.);
    }
    let left = [0.125, 0.].repeat(120);
    let right = [0., 0.25].repeat(120);
    let mut out = [0.; 240];
    assert!(tracks[0].write(&[0.75]).is_err());
    assert!(tracks[0].write(&[f32::NAN, 1.]).is_err());
    for tick in 0..4 {
        for track in &mut tracks[..3] {
            track.write(&left).unwrap();
        }
        if tick != 1 {
            tracks[3].write(&right).unwrap();
        }
        if tick == 3 {
            tracks[3].level(f32::NAN);
        }
        m.mix(&mut out);
        assert!(out.iter().all(|s| s.is_finite()));
        assert!((out[238] - 0.375).abs() < 0.001);
        let expected = if tick % 2 == 0 { 0.25 } else { 0. };
        assert!((out[239] - expected).abs() < 0.001);
    }
}
#[test]
fn active_mix_mute_and_limiter() {
    let a = SessionId([1; 16]);
    let b = SessionId([2; 16]);
    let mut m = Mixer {
        channels: 2,
        active: Some(a),
        ..Default::default()
    };
    let (tx, mut reference) = RingBuffer::new(240);
    m.references.push(tx);
    let mut x = m.add(a, 2);
    let mut y = m.add(b, 2);
    x.level(0.5);
    y.level(1.);
    let mut out = [0.; 480];
    for (mix, level, expected) in [(false, 1., 0.4), (true, 1., 1.), (true, 0., 0.4)] {
        y.level(level);
        m.mix_all = mix;
        x.write(&[0.8; 480]).unwrap();
        y.write(&[0.8; 480]).unwrap();
        m.mix(&mut out);
        assert!((out[479] - expected).abs() < 0.001);
        let mut echo = [0.; 240];
        let _ = reference.pop_partial_slice(&mut echo);
        assert_eq!(echo[239], out[479]);
    }
}
