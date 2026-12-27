use rtrb::{Consumer, Producer, RingBuffer};
use std::io;

pub enum Port {
    Speakers,
    Microphone,
    System,
    Process(u32),
    #[cfg(target_os = "linux")]
    Guest(crate::SeatBus, bool),
    Loopback(String),
    Inject(String),
}
pub struct Device {
    pub input: Consumer<f32>,
    pub output: Producer<f32>,
    pub(crate) native: crate::platform::Stream,
}
pub(crate) struct Edge {
    pub capture: Producer<f32>,
    pub playback: Consumer<f32>,
    pub channels: usize,
    last: [f32; 8],
}
impl Edge {
    pub fn record(&mut self, src: &[f32]) {
        let n = src.len().min(self.capture.slots());
        let _ = self
            .capture
            .push_partial_slice(&src[..n - n % self.channels]);
    }
    pub fn render(&mut self, dst: &mut [f32]) {
        let (data, silent) = self.playback.pop_partial_slice(dst);
        if let Some(frame) = data.chunks_exact(self.channels).next_back() {
            self.last[..self.channels].copy_from_slice(frame);
        }
        for frame in silent.chunks_exact_mut(self.channels) {
            for (s, last) in frame.iter_mut().zip(&mut self.last) {
                *last *= 0.94;
                *s = *last;
            }
        }
    }
}
impl Device {
    pub fn open(port: Port, channels: u8) -> io::Result<Self> {
        if !matches!(channels, 1 | 2 | 6 | 8) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let channels = channels as usize;
        let (capture, input) = RingBuffer::new(2400 * channels);
        let (output, playback) = RingBuffer::new(1440 * channels);
        let edge = Edge {
            capture,
            playback,
            channels,
            last: [0.; 8],
        };
        let native = crate::platform::Stream::open(port, edge)?;
        Ok(Self {
            input,
            output,
            native,
        })
    }
    pub fn tick(&mut self) -> io::Result<()> {
        self.native.tick()
    }
}
// The seat broker emits 7.1 in WAVE order at a fixed 120-frame quantum.
// Fold down once per subscriber on the broker reader, outside the RT loop.
#[cfg(any(test, target_os = "linux"))]
pub(crate) struct SeatTap {
    pub ch: usize,
    pub tx: Producer<f32>,
}
#[cfg(any(test, target_os = "linux"))]
impl SeatTap {
    pub fn write(&mut self, pcm: &[f32]) -> bool {
        if self.tx.is_abandoned() {
            return false;
        }
        if self.tx.slots() < pcm.len() / 8 * self.ch {
            return true;
        }
        if self.ch == 8 {
            let _ = self.tx.push_partial_slice(pcm);
        } else {
            for x in pcm.as_chunks::<8>().0 {
                let left = x[4] + x[6];
                let right = x[5] + x[7];
                let center = x[2] * std::f32::consts::FRAC_1_SQRT_2;
                let frame = if self.ch == 6 {
                    [x[0], x[1], x[2], x[3], left, right]
                } else {
                    [
                        x[0] + center + 0.5 * left,
                        x[1] + center + 0.5 * right,
                        0.,
                        0.,
                        0.,
                        0.,
                    ]
                };
                for s in &frame[..self.ch] {
                    let _ = self.tx.push(s.clamp(-1., 1.));
                }
            }
        }
        true
    }
}
#[test]
fn seat_downmix_preserves_direction_and_does_not_publish_partial_frames() {
    let block = [0., 0.25, 0., 0.5, 0.2, 0., 0.4, 0.];
    for ch in [2, 6, 8] {
        let (tx, mut rx) = RingBuffer::new(ch + 1);
        let mut tap = SeatTap { tx, ch };
        assert!(tap.write(&block));
        assert!(tap.write(&block));
        assert_eq!(rx.slots(), ch);
        let mut data = [0.; 8];
        let _ = rx.pop_partial_slice(&mut data);
        match ch {
            2 => assert_eq!(data[..2], [0.3, 0.25]),
            6 => assert_eq!(data[..6], [0., 0.25, 0., 0.5, 0.6, 0.]),
            _ => assert_eq!(data, block),
        }
        drop(rx);
        assert!(!tap.write(&block));
    }
}
#[cfg(test)]
mod realtime {
    use super::*;
    use std::{
        alloc::{GlobalAlloc, Layout, System},
        cell::Cell,
    };

    struct Count;
    thread_local! {
        static OPS: Cell<Option<usize>> = const { Cell::new(None) };
    }
    fn observe() {
        OPS.with(|ops| {
            if let Some(n) = ops.get() {
                ops.set(Some(n + 1))
            }
        });
    }
    // Count only this test thread so parallel codec tests remain independent.
    unsafe impl GlobalAlloc for Count {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            observe();
            System.alloc(layout)
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            observe();
            System.dealloc(ptr, layout)
        }
    }
    #[global_allocator]
    static ALLOCATOR: Count = Count;

    #[test]
    fn pcm_callbacks_do_not_touch_the_allocator() {
        for channels in [1, 2, 6, 8] {
            let (capture, mut rx) = RingBuffer::new(487 * channels);
            let (mut tx, playback) = RingBuffer::new(487 * channels);
            let mut edge = Edge {
                capture,
                playback,
                channels,
                last: [0.; 8],
            };
            let mut out = [0.; 480 * 8];
            OPS.with(|o| o.set(Some(0)));
            for n in [120, 240, 480, 120, 480] {
                let buf = &mut out[..n * channels];
                edge.record(buf);
                let _ = rx.pop_partial_slice(&mut buf[..120 * channels]);
                let _ = tx.push_partial_slice(&buf[..120 * channels]);
                edge.render(buf);
            }
            assert_eq!(OPS.with(|o| o.replace(None)), Some(0));
        }
    }
}
#[test]
fn callback_wrap_and_underflow() {
    let (capture, mut rx) = RingBuffer::new(4);
    let (mut tx, playback) = RingBuffer::new(4);
    let mut edge = Edge {
        capture,
        playback,
        channels: 2,
        last: [0.; 8],
    };
    edge.record(&[0., 1., 2., 3., 4., 5.]);
    assert_eq!(rx.pop().unwrap(), 0.);
    assert_eq!(rx.slots(), 3);
    let _ = tx.push_partial_slice(&[0.5, -0.5]);
    let mut dst = [1.; 128];
    edge.render(&mut dst);
    assert_eq!(&dst[..2], &[0.5, -0.5]);
    assert!(dst[127].abs() < 0.02);
}
