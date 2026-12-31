//! Run with --release --test latency -- --ignored --nocapture on the host.
use std::time::{Duration, Instant};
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
    let paced = std::env::var_os("WD_BENCH_PACED").is_some();
    let scroll = std::env::var_os("WD_BENCH_SCROLL").is_some();
    let verify = std::env::var_os("WD_BENCH_DECODE").is_some();
    let max_kbps = std::env::var("WD_BENCH_KBPS")
        .map(|s| s.parse().expect("expected an integer bitrate in kbit/s"))
        .unwrap_or(6000);
    for (width, height) in [(1280, 720), (1920, 1080)] {
        let profile = VideoProfile {
            width,
            height,
            fps: 60,
            max_kbps,
            adaptive: false,
            codec: Codec::H264,
        };
        let mut decoder = verify
            .then(|| Ffmpeg::new(Backend::Software, profile.clone(), Chroma::Yuv420).unwrap());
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
        let mut wire = Vec::new();
        let mut trace = Vec::new();
        let mut drained_us = 0;
        let epoch = Instant::now();
        for sequence in 0..132 {
            let due_us = sequence * 1_000_000 / 60;
            if paced {
                std::thread::sleep(Duration::from_micros(due_us).saturating_sub(epoch.elapsed()));
            }
            let mut surface = pixels.clone();
            if scroll {
                surface
                    .bgra
                    .rotate_left((sequence as usize * 7 % input.1 as usize) * stride * 4);
            }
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
            // Replay sizes in order over an ideal 8 Mbit/s bottleneck at 60 FPS.
            // One byte per microsecond. Include any backlog from earlier frames.
            drained_us = drained_us.max(due_us) + frame.data.len() as u64;
            if sequence == 0 {
                assert!(frame.keyframe);
            }
            if frame.keyframe {
                keyframes += 1;
            }
            if sequence >= 12 {
                times.push(us);
                sizes.push(frame.data.len());
                wire.push(drained_us - due_us);
                trace.push((us as u64, frame.data.len() as u64));
            }
            if let Some(decoder) = &mut decoder {
                let decoded = decoder.decode(frame).unwrap();
                assert!(decoded.valid());
                assert_eq!((decoded.width, decoded.height), (width, height));
                // The center of the moving gray patch must stay in the same place.
                let x = (sequence as usize * 10 + 128) * width as usize / stride;
                let y = 150 * height as usize / input.1 as usize;
                let i = (y * width as usize + x) * 4;
                assert!(decoded.bgra[i..i + 3].iter().all(|v| v.abs_diff(200) < 30));
            }
        }
        assert!(
            (2..132).contains(&keyframes),
            "expected periodic IDRs and dependent frames"
        );
        times.sort_unstable();
        sizes.sort_unstable();
        wire.sort_unstable();
        println!("{backend:?} {}p -> {height}p, 60 FPS, {max_kbps} kbps: encode p50/p95 {} / {} us, bytes mean/p95/max {} / {} / {}",
            input.1, times[60], times[114], sizes.iter().sum::<usize>() / sizes.len(), sizes[114], sizes[119]);
        println!("paced={paced} scroll={scroll}, encode max {} us, modeled 8 Mbps queue + send p50/p95/max {} / {} / {} us",
            times[119], wire[60], wire[114], wire[119]);
        for (rtt_ms, credits) in [(40, 4), (52, 5), (60, 5), (75, 6), (84, 6), (110, 6)] {
            for window in [3, credits] {
                replay(&trace, rtt_ms, window);
            }
        }
    }
}

// Closed-loop model of a fixed path, not a measured network RTT. The host
// waits for both a frame credit and its FPS deadline before starting capture.
// Each returned credit arrives one propagation RTT after the last byte
// leaves the bottleneck. No retransmits, decoder or adaptation are simulated.
fn replay(trace: &[(u64, u64)], rtt_ms: u64, window: usize) {
    let mut credits = vec![0; window];
    let mut due = 0;
    let mut drained = 0;
    let mut ages = Vec::new();
    let mut start = 0;
    for (i, &(encode, bytes)) in trace.iter().cycle().take(trace.len() * 10).enumerate() {
        let credit = &mut credits[i % window];
        let capture = due.max(*credit);
        let ready = capture + encode;
        due = ready.max(capture + 16_667);
        drained = drained.max(ready) + bytes; // 8 Mbit/s
        *credit = drained + rtt_ms * 1000;
        if i == trace.len() - 1 {
            start = drained;
        } else if i >= trace.len() {
            ages.push(drained - capture + rtt_ms * 500);
        }
    }
    ages.sort_unstable();
    let fps = ages.len() as f64 * 1e6 / (drained - start) as f64;
    println!("model 8 Mbps, {rtt_ms} ms RTT, {window} credits: {fps:.1} FPS, capture to arrival p95 {} us",
        ages[ages.len() * 95 / 100]);
}
