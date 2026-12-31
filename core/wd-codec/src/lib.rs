use wd_capture::Frame;
use wd_protocol::VideoProfile;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Nvenc,
    Amf,
    Qsv,
    VaApi,
    MediaCodec,
    Software,
}
pub struct AccessUnit {
    pub sequence: u64,
    pub keyframe: bool,
    pub data: Vec<u8>,
}
pub trait VideoCodec {
    type Surface;
    type Error;
    fn configure(
        &mut self,
        preferred: Backend,
        profile: VideoProfile,
        software_fallback: bool,
    ) -> Result<Backend, Self::Error>;
    fn encode(&mut self, frame: Frame<Self::Surface>) -> Result<AccessUnit, Self::Error>;
    fn decode(&mut self, unit: AccessUnit) -> Result<Self::Surface, Self::Error>;
}
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver},
    time::Duration,
};
use wd_capture::Pixels;
use wd_protocol::{Chroma, Codec};

fn format(codec: &Codec) -> &'static str {
    match codec {
        Codec::H264 => "h264",
        Codec::Hevc => "hevc",
        Codec::Av1 => "av1",
    }
}
fn encoder(b: Backend, c: &Codec) -> String {
    let suffix = match b {
        Backend::Nvenc => "nvenc",
        Backend::Amf => "amf",
        Backend::Qsv => "qsv",
        Backend::VaApi => "vaapi",
        Backend::MediaCodec => "mediacodec",
        Backend::Software => {
            return match c {
                Codec::H264 => "libx264",
                Codec::Hevc => "libx265",
                Codec::Av1 => "libaom-av1",
            }
            .into()
        }
    };
    format!("{}_{suffix}", format(c))
}
fn err() -> io::Error {
    io::Error::other("FFmpeg codec unavailable or invalid packet")
}
fn ffmpeg() -> Command {
    // A portable bundle must also work from an unrelated working directory.
    #[cfg(windows)]
    let mut c = {
        use std::os::windows::process::CommandExt;
        let bundled = std::env::current_exe()
            .ok()
            .map(|p| p.with_file_name("ffmpeg.exe"))
            .filter(|p| p.is_file());
        let mut command = Command::new(bundled.unwrap_or_else(|| "ffmpeg.exe".into()));
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        command
    };
    #[cfg(not(windows))]
    let mut c = Command::new("ffmpeg");
    c.args(["-nostdin", "-loglevel", "quiet", "-hide_banner"]);
    c
}
struct Encoder {
    input: (u32, u32),
    _child: WorkerProcess,
    frames: mpsc::SyncSender<Vec<u8>>,
    rx: Receiver<Vec<u8>>,
}
/// Own the subprocess before acquiring any pipe. All failure paths including
/// startup errors and blocked I/O must close the pipes and reap the child.
struct WorkerProcess(Child);
impl Drop for WorkerProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
impl Encoder {
    fn start(
        b: Backend,
        p: &VideoProfile,
        chroma: Chroma,
        input: (u32, u32),
        inter: bool,
        nvenc_low_delay: bool,
    ) -> io::Result<Self> {
        let mut cmd = ffmpeg();
        if b == Backend::VaApi {
            cmd.args(["-vaapi_device", "/dev/dri/renderD128"]);
        }
        let pix = if chroma == Chroma::Yuv444 {
            "yuv444p"
        } else if b == Backend::Nvenc {
            "nv12"
        } else {
            "yuv420p"
        };
        // Prefer a lower-cost scaler for downsampled high-rate streams.
        // Keep the original filter for 1:1, upscaling and high chroma modes.
        let flags =
            if p.fps >= 60 && input.0 > p.width && input.1 > p.height && chroma == Chroma::Yuv420 {
                ":flags=bilinear"
            } else {
                ""
            };
        let filter = if b == Backend::VaApi {
            if chroma == Chroma::Yuv444 {
                return Err(io::ErrorKind::Unsupported.into());
            }
            format!("scale={}:{}{flags},format=nv12,hwupload", p.width, p.height)
        } else if nvenc_low_delay && input.0 > p.width && input.1 > p.height {
            // Scale BGRA on the encoder GPU, avoiding a CPU resize + conversion.
            format!(
                "hwupload_cuda,scale_cuda={}:{}:interp_algo=bilinear",
                p.width, p.height
            )
        } else if input == (p.width, p.height) && inter && b == Backend::Nvenc {
            // NVENC accepts BGRA directly. Avoid a full CPU color conversion.
            "null".into()
        } else {
            format!("scale={}:{}{flags},format={pix}", p.width, p.height)
        };
        cmd.args([
            "-f",
            "rawvideo",
            "-pix_fmt",
            "bgra",
            "-video_size",
            &format!("{}x{}", input.0, input.1),
            "-framerate",
            &p.fps.to_string(),
            "-i",
            "pipe:0",
            "-map",
            "0:v",
            "-vf",
            &filter,
            "-c:v",
            &encoder(b, &p.codec),
            "-b:v",
            &format!("{}k", p.max_kbps),
            "-bf",
            "0",
            "-g",
            &if inter { p.fps } else { 1 }.to_string(),
            "-threads",
            "2",
        ]);
        if inter {
            // Bound bursts at scene changes without adding a lookahead queue.
            let vbv = (p.max_kbps * 2).div_ceil(p.fps as u32).max(16);
            cmd.args([
                "-maxrate",
                &format!("{}k", p.max_kbps),
                "-bufsize",
                &format!("{vbv}k"),
            ]);
        }
        match b {
            Backend::Software if p.codec == Codec::Av1 => {
                cmd.args([
                    "-usage",
                    "realtime",
                    "-lag-in-frames",
                    "0",
                    "-cpu-used",
                    "8",
                ]);
            }
            Backend::Software => {
                cmd.args(["-preset", "ultrafast", "-tune", "zerolatency"]);
                if inter {
                    cmd.args(["-crf", "18"]);
                }
                if p.codec == Codec::Hevc {
                    cmd.args(["-x265-params", "log-level=none:pools=none"]);
                }
            }
            Backend::Nvenc => {
                cmd.args(["-tune", "ull", "-zerolatency", "1", "-delay", "0"]);
                if inter {
                    cmd.args(["-preset", "p1", "-rc", "vbr", "-rc-lookahead", "0"]);
                    if nvenc_low_delay {
                        // Spatial rate estimation within the same frame reduces
                        // bursts without buffering any future reference frames.
                        cmd.args(["-multipass", "qres"]);
                    }
                }
            }
            Backend::Qsv => {
                cmd.args(["-async_depth", "1", "-low_delay_brc", "1"]);
            }
            Backend::Amf => {
                cmd.args(["-usage", "ultralowlatency"]);
            }
            Backend::VaApi => {
                cmd.args(["-async_depth", "1"]);
            }
            _ => {}
        }
        let mux = if p.codec == Codec::Av1 {
            "obu"
        } else {
            format(&p.codec)
        };
        // The first tee sink announces each access unit's byte count. Both
        // pipes must be drained concurrently with the raw frame writer.
        let child = cmd
            .args([
                "-f",
                "tee",
                &format!("[f=framecrc:flush_packets=1]pipe:2|[f={mux}:flush_packets=1]pipe:1"),
            ])
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut child = WorkerProcess(child);
        let mut out = child.0.stdout.take().ok_or_else(err)?;
        let meta = child.0.stderr.take().ok_or_else(err)?;
        let mut stdin = child.0.stdin.take().ok_or_else(err)?;
        let (frames, pending) = mpsc::sync_channel::<Vec<u8>>(1);
        std::thread::Builder::new()
            .name("wd-encode-input".into())
            .spawn(move || {
                for frame in pending {
                    if stdin.write_all(&frame).is_err() {
                        break;
                    }
                }
            })?;
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("wd-encode-output".into())
            .spawn(move || {
                for line in BufReader::new(meta).lines().map_while(Result::ok) {
                    if !line.starts_with("0,") {
                        continue;
                    }
                    let Some(n) = line
                        .split(',')
                        .nth(4)
                        .and_then(|s| s.trim().parse::<usize>().ok())
                    else {
                        break;
                    };
                    if !(1..=16_777_216).contains(&n) {
                        break;
                    }
                    let mut data = vec![0; n];
                    if out.read_exact(&mut data).is_err() || tx.send(data).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            input,
            _child: child,
            frames,
            rx,
        })
    }
    fn push(&mut self, pix: Pixels) -> io::Result<Vec<u8>> {
        self.frames.try_send(pix.bgra).map_err(|_| err())?;
        self.rx
            .recv_timeout(Duration::from_secs(4))
            .map_err(|_| err())
    }
}
pub struct Ffmpeg {
    backend: Backend,
    basic_nvenc: bool,
    profile: VideoProfile,
    streaming: bool,
    fallback: bool,
    slow_frames: u8,
    pub chroma: Chroma,
    worker: Option<Encoder>,
    #[cfg(any(windows, target_os = "linux"))]
    decoder: Option<openh264::decoder::Decoder>,
}
impl Ffmpeg {
    pub fn new(backend: Backend, profile: VideoProfile, chroma: Chroma) -> io::Result<Self> {
        profile.validate()?;
        Ok(Self {
            backend,
            basic_nvenc: false,
            profile,
            streaming: false,
            fallback: false,
            slow_frames: 0,
            chroma,
            worker: None,
            #[cfg(any(windows, target_os = "linux"))]
            decoder: None,
        })
    }
    /// Only persistent H.264 4:2:0 decoders can consume dependent frames.
    /// Probes and single-frame consumers keep the independent-frame mode.
    pub fn stream(
        backend: Backend,
        profile: VideoProfile,
        chroma: Chroma,
        fallback: bool,
    ) -> io::Result<Self> {
        let mut codec = Self::new(backend, profile, chroma)?;
        codec.streaming = true;
        codec.fallback = fallback;
        Ok(codec)
    }
    fn inter(&self) -> bool {
        self.streaming && self.profile.codec == Codec::H264 && self.chroma == Chroma::Yuv420
    }
    fn nvenc_low_delay(&self) -> bool {
        self.backend == Backend::Nvenc && self.inter() && !self.basic_nvenc
    }
    pub fn reconfigure(&mut self, profile: VideoProfile) -> io::Result<()> {
        profile.validate()?;
        if self.profile != profile {
            self.worker = None;
            self.profile = profile
        }
        Ok(())
    }
    pub fn active_backend(&self) -> Backend {
        self.backend
    }
    pub fn request_idr(&mut self) {
        if !self.streaming || self.inter() {
            self.worker = None
        }
    }
    // A saturated graphics queue can make even a tiny NVENC frame take
    // 100 ms. Count only warm frames, never FFmpeg startup or an IDR restart.
    fn observe_time(&mut self, elapsed: Duration) {
        if !self.fallback || self.backend == Backend::Software || !self.inter() {
            return;
        }
        let limit = Duration::from_micros((1_500_000 / self.profile.fps as u64).max(25_000));
        if elapsed > limit {
            self.slow_frames = self.slow_frames.saturating_add(1);
        } else {
            self.slow_frames = 0;
        }
    }
    fn push(&mut self, pix: Pixels) -> io::Result<Vec<u8>> {
        let input = (pix.width, pix.height);
        if self.worker.as_ref().is_none_or(|w| w.input != input) {
            self.worker = Some(Encoder::start(
                self.backend,
                &self.profile,
                self.chroma,
                input,
                self.inter(),
                self.nvenc_low_delay(),
            )?);
        }
        self.worker
            .as_mut()
            .ok_or_else(err)?
            .push(pix)
            .inspect_err(|_| self.worker = None)
    }
    #[cfg(any(windows, target_os = "linux"))]
    fn h264(&mut self, bytes: &[u8]) -> io::Result<Pixels> {
        use openh264::{decoder::Decoder, formats::YUVSource};
        if self.decoder.is_none() {
            self.decoder = Some(Decoder::new().map_err(|_| err())?)
        }
        let decoder = self.decoder.as_mut().ok_or_else(err)?;
        let frame = decoder.decode(bytes).map_err(|_| err())?.ok_or_else(err)?;
        let (width, height) = (self.profile.width, self.profile.height);
        if frame.dimensions() != (width as usize, height as usize) {
            return Err(err());
        }
        let mut bgra = vec![0; (width * height * 4) as usize];
        frame.write_rgba8(&mut bgra);
        for pixel in bgra.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        Ok(Pixels {
            width,
            height,
            bgra,
        })
    }
    fn decode_with(&self, data: Vec<u8>, hw: Option<&str>) -> io::Result<Pixels> {
        if data.is_empty() || data.len() > 16_777_216 {
            return Err(err());
        }
        let mut cmd = ffmpeg();
        if let Some(accel) = hw {
            cmd.args(["-hwaccel", accel]);
        }
        let p = &self.profile;
        let child = cmd
            .args([
                "-max_pixels",
                "67108864",
                "-threads",
                "2",
                "-f",
                if p.codec == Codec::Av1 {
                    "obu"
                } else {
                    format(&p.codec)
                },
                "-i",
                "pipe:0",
                "-frames:v",
                "1",
                "-vf",
                &format!("scale={}:{}", p.width, p.height),
                "-pix_fmt",
                "bgra",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut child = WorkerProcess(child);
        let mut input = child.0.stdin.take().ok_or_else(err)?;
        let output = child.0.stdout.take().ok_or_else(err)?;
        let size = (p.width * p.height * 4) as usize;
        let writer = std::thread::Builder::new()
            .name("wd-decode-input".into())
            .spawn(move || input.write_all(&data))?;
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("wd-decode-output".into())
            .spawn(move || {
                let mut bgra = Vec::with_capacity(size + 1);
                let result = output
                    .take(size as u64 + 1)
                    .read_to_end(&mut bgra)
                    .map(|_| bgra);
                let _ = tx.send(result);
            })?;
        let deadline = std::time::Instant::now() + Duration::from_secs(4);
        let bgra = rx
            .recv_timeout(Duration::from_secs(4))
            .map_err(|_| err())??;
        while !writer.is_finished() || child.0.try_wait()?.is_none() {
            if std::time::Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        writer.join().map_err(|_| err())??;
        let pixels = Pixels {
            width: p.width,
            height: p.height,
            bgra,
        };
        if !child.0.wait()?.success() || !pixels.valid() {
            return Err(err());
        }
        Ok(pixels)
    }
}
// A 2:1 desktop reduction (1440p to 720p, 4K to 1080p) needs only
// one quarter of the pipe bandwidth. Average each 2x2 BGRA block with
// independent 16-bit lanes so adjacent color components cannot carry.
#[cfg(any(windows, target_os = "linux"))]
fn half_size(pix: Pixels) -> Pixels {
    let width = pix.width / 2;
    let height = pix.height / 2;
    let row = width as usize * 8;
    let mut bgra = vec![0; row * height as usize / 2];
    for (pair, output) in pix
        .bgra
        .chunks_exact(row * 2)
        .zip(bgra.chunks_exact_mut(row / 2))
    {
        let (top, bottom) = pair.split_at(row);
        for ((&a, &b), dst) in top
            .as_chunks::<8>()
            .0
            .iter()
            .zip(bottom.as_chunks::<8>().0)
            .zip(output.as_chunks_mut::<4>().0)
        {
            let a = u64::from_le_bytes(a);
            let b = u64::from_le_bytes(b);
            let average = |a: u64, b: u64| {
                let mask = 0x00ff_00ff_00ff_00ff;
                let sum = (a & mask) + (b & mask);
                ((sum + (sum >> 32) + 0x0002_0002) >> 2) as u32 & 0x00ff_00ff
            };
            let pixel = average(a, b) | (average(a >> 8, b >> 8) << 8);
            *dst = pixel.to_le_bytes();
        }
    }
    Pixels {
        width,
        height,
        bgra,
    }
}

impl VideoCodec for Ffmpeg {
    type Surface = Pixels;
    type Error = io::Error;
    fn configure(
        &mut self,
        preferred: Backend,
        profile: VideoProfile,
        fallback: bool,
    ) -> io::Result<Backend> {
        let mut next = Self::new(preferred, profile, self.chroma)?;
        if next.sample().is_err() {
            if !fallback || preferred == Backend::Software {
                return Err(err());
            }
            next.backend = Backend::Software;
            next.worker = None;
            next.sample()?;
        }
        *self = next;
        Ok(self.backend)
    }
    fn encode(&mut self, frame: Frame<Pixels>) -> io::Result<AccessUnit> {
        let pix = frame.surface;
        if !pix.valid() {
            return Err(err());
        }
        #[cfg(any(windows, target_os = "linux"))]
        let pix = if self.inter()
            && pix.width == self.profile.width * 2
            && pix.height == self.profile.height * 2
        {
            half_size(pix)
        } else {
            pix
        };
        if self.slow_frames >= 3 {
            self.worker = None;
            self.backend = Backend::Software;
            self.slow_frames = 0;
        }
        // Probe with the real input, once. A synthetic warm-up would start a
        // second process and could become a reference frame the peer never saw.
        let cold = self
            .worker
            .as_ref()
            .is_none_or(|w| w.input != (pix.width, pix.height));
        let retry = cold && self.backend != Backend::Software;
        let backup = (retry && (self.nvenc_low_delay() || self.fallback)).then(|| pix.clone());
        let started = std::time::Instant::now();
        let mut result = self.push(pix);
        if let Some(backup) = backup {
            if result.is_err() && self.nvenc_low_delay() {
                // Older FFmpeg/driver pairs can have h264_nvenc without
                // scale_cuda or multipass. Keep hardware encoding first.
                self.basic_nvenc = true;
                result = self.push(backup.clone());
            }
            if result.is_err() && self.fallback {
                self.backend = Backend::Software;
                result = self.push(backup);
            }
        }
        let data = result?;
        if !cold {
            self.observe_time(started.elapsed());
        }
        Ok(AccessUnit {
            sequence: frame.sequence,
            keyframe: !self.inter() || h264_idr(&data),
            data,
        })
    }
    fn decode(&mut self, unit: AccessUnit) -> io::Result<Pixels> {
        if unit.data.is_empty() || unit.data.len() > 16_777_216 {
            return Err(err());
        }
        #[cfg(any(windows, target_os = "linux"))]
        if self.profile.codec == Codec::H264 && self.chroma == Chroma::Yuv420 {
            if let Ok(frame) = self.h264(&unit.data) {
                return Ok(frame);
            }
            self.decoder = None;
        }
        if !unit.keyframe {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.decode_with(unit.data, None)
    }
}
// Annex B start codes have three or four bytes. Stop at the first coded
// slice, skipping parameter sets, SEI and delimiters.
fn h264_idr(data: &[u8]) -> bool {
    for nal in data.windows(4) {
        if nal[..3] == [0, 0, 1] {
            match nal[3] & 0x1f {
                5 => return true,
                1..=4 => return false,
                _ => {}
            }
        }
    }
    false
}
impl Ffmpeg {
    fn sample(&mut self) -> io::Result<Vec<u8>> {
        let now = std::time::Instant::now();
        self.encode(Frame {
            sequence: 0,
            start: now,
            ready: now,
            surface: Pixels {
                width: 128,
                height: 128,
                bgra: vec![127; 128 * 128 * 4],
            },
        })
        .map(|u| u.data)
    }
}
pub fn probe(b: Backend) -> (bool, bool) {
    let profile = VideoProfile {
        width: 640,
        height: 480,
        fps: 60,
        max_kbps: 1500,
        adaptive: false,
        codec: Codec::H264,
    };
    let Ok(mut f) = Ffmpeg::new(b, profile, Chroma::Yuv420) else {
        return (false, false);
    };
    let test = f.sample();
    let enc = test.is_ok();
    let test = test.or_else(|_| {
        f.backend = Backend::Software;
        f.worker = None;
        f.sample()
    });
    let hw = match b {
        Backend::Nvenc => Some("cuda"),
        Backend::Qsv => Some("qsv"),
        Backend::Amf => Some("d3d11va"),
        Backend::VaApi => Some("vaapi"),
        _ => None,
    };
    (
        enc,
        test.is_ok_and(|bytes| f.decode_with(bytes, hw).is_ok()),
    )
}
#[test]
#[cfg(any(windows, target_os = "linux"))]
fn downsample_preserves_channels_and_rounds_once() {
    let input = Pixels {
        width: 4,
        height: 2,
        bgra: vec![
            255, 0, 0, 255, 0, 255, 0, 255, 1, 2, 3, 4, 1, 2, 3, 4, 0, 0, 255, 255, 255, 255, 0,
            255, 1, 2, 3, 4, 1, 2, 3, 4,
        ],
    };
    let out = half_size(input);
    assert!(out.valid());
    assert_eq!(out.bgra, [128, 128, 64, 255, 1, 2, 3, 4]);
}

#[test]
#[cfg(any(windows, target_os = "linux"))]
fn streaming_h264_decodes_across_idr_and_overload() {
    if Command::new("ffmpeg").arg("-version").output().is_err() {
        return;
    }
    let profile = VideoProfile {
        width: 128,
        height: 128,
        fps: 60,
        max_kbps: 1500,
        adaptive: true,
        codec: Codec::H264,
    };
    let mut enc = Ffmpeg::stream(Backend::Nvenc, profile.clone(), Chroma::Yuv420, true).unwrap();
    let mut dec = Ffmpeg::new(Backend::Software, profile.clone(), Chroma::Yuv420).unwrap();
    let slow = Duration::from_millis(100);
    enc.observe_time(slow);
    enc.observe_time(slow);
    enc.observe_time(Duration::from_millis(3));
    assert_eq!(enc.slow_frames, 0);
    let mut fixed = Ffmpeg::stream(Backend::Nvenc, profile, Chroma::Yuv420, false).unwrap();
    for _ in 0..3 {
        enc.observe_time(slow);
        fixed.observe_time(slow);
    }
    assert_eq!(fixed.slow_frames, 0);
    assert_eq!(enc.slow_frames, 3);
    for sequence in 0..6 {
        if sequence == 3 {
            enc.request_idr();
        }
        let now = std::time::Instant::now();
        let unit = enc
            .encode(Frame {
                sequence,
                start: now,
                ready: now,
                surface: Pixels {
                    width: 128,
                    height: 128,
                    bgra: vec![127; 128 * 128 * 4],
                },
            })
            .unwrap();
        assert_eq!(enc.active_backend(), Backend::Software);
        assert_eq!(unit.keyframe, sequence % 3 == 0);
        assert!(dec.decode(unit).unwrap().bgra[0].abs_diff(127) < 6);
    }
}

#[test]
fn software_loopback() {
    if Command::new("ffmpeg").arg("-version").output().is_err() {
        return;
    }
    let mut codec = Ffmpeg::new(
        Backend::Software,
        VideoProfile {
            width: 128,
            height: 128,
            fps: 60,
            max_kbps: 1500,
            adaptive: true,
            codec: Codec::H264,
        },
        Chroma::Yuv420,
    )
    .unwrap();
    // The desktop FFmpeg distribution has no Android MediaCodec encoder.
    #[cfg(any(windows, target_os = "linux"))]
    assert_eq!(
        codec
            .configure(Backend::MediaCodec, codec.profile.clone(), true)
            .unwrap(),
        Backend::Software
    );
    for width in [128, 128, 96, 128] {
        codec
            .reconfigure(VideoProfile {
                width,
                ..codec.profile.clone()
            })
            .unwrap();
        let data = codec.sample().unwrap();
        #[cfg(any(windows, target_os = "linux"))]
        {
            let frame = codec.h264(&data).unwrap();
            assert_eq!(frame.width, width);
            assert!(frame.bgra[0].abs_diff(127) < 6)
        }
        let pix = codec.decode_with(data, None).unwrap();
        assert!(pix.bgra[0].abs_diff(127) < 6)
    }
}
