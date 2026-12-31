//! Run with --release --test latency -- --ignored --nocapture on the host.
use std::time::Instant;
use wd_capture::{Frame, Pixels};
use wd_codec::{Backend, Ffmpeg, VideoCodec};
use wd_protocol::{Chroma, Codec, VideoProfile};

#[test]
#[ignore = "requires FFmpeg and a local encoder"]
fn desktop_latency() {
    let backend = match std::env::var("WD_BENCH_ENCODER").as_deref() {
        Ok("nvenc") => Backend::Nvenc,
        Ok("amf") => Backend::Amf,
        Ok("qsv") => Backend::Qsv,
        _ => Backend::Software,
    };
    let input = match std::env::var("WD_BENCH_HEIGHT").as_deref() {
        Ok("1440") => (2560, 1440),
        Ok("2160") => (3840, 2160),
        _ => (1920, 1080),
    };
    for (width, height) in [(1280, 720), (1920, 1080)] {
        let profile = VideoProfile {
            width,
            height,
            fps: 60,
            max_kbps: 6000,
            adaptive: false,
            codec: Codec::H264,
        };
        let mut codec = Ffmpeg::stream(backend, profile, Chroma::Yuv420, false).unwrap();
        // Repeatable desktop-like workload with a moving patch over a fixed pattern.
        let stride = input.0 as usize;
        let mut pixels = Pixels {
            width: input.0,
            height: input.1,
            bgra: vec![0; stride * input.1 as usize * 4],
        };
        for (i, p) in pixels.bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i % stride, i / stride);
            let ink = y % 24 < 12 && (x % 11 < 2 || (x + y) % 17 < 3);
            p.copy_from_slice(if ink {
                &[228, 227, 225, 255]
            } else {
                &[53, 41, 38, 255]
            });
        }
        let mut times = Vec::new();
        let mut keyframes = 0;
        let mut sizes = Vec::new();
        for sequence in 0..132 {
            let mut surface = pixels.clone();
            for y in 80..220 {
                let offset = (y * stride + sequence as usize * 10) * 4;
                surface.bgra[offset..offset + 256 * 4].fill(200);
            }
            let start = Instant::now();
            let frame = codec
                .encode(Frame {
                    sequence,
                    start,
                    ready: start,
                    surface,
                })
                .unwrap();
            let us = start.elapsed().as_micros();
            if sequence == 0 {
                assert!(frame.keyframe);
            }
            if frame.keyframe {
                keyframes += 1;
            }
            if sequence >= 12 {
                times.push(us);
                sizes.push(frame.data.len());
            }
        }
        assert!(
            (2..132).contains(&keyframes),
            "expected periodic IDRs and dependent frames"
        );
        times.sort_unstable();
        sizes.sort_unstable();
        println!("{backend:?} {}p -> {height}p, 60 FPS: encode p50/p95 {} / {} us, bytes mean/p95/max {} / {} / {}",
            input.1, times[60], times[114], sizes.iter().sum::<usize>() / sizes.len(), sizes[114], sizes[119]);
    }
}
