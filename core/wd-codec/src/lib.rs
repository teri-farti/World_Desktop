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
    fn start(b: Backend, p: &VideoProfile, chroma: Chroma, input: (u32, u32)) -> io::Result<Self> {
        let mut cmd = ffmpeg();
        if b == Backend::VaApi {
            cmd.args(["-vaapi_device", "/dev/dri/renderD128"]);
        }
        let pix = if chroma == Chroma::Yuv444 {
            "yuv444p"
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
            "1",
            "-threads",
            "2",
        ]);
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
                if p.codec == Codec::Hevc {
                    cmd.args(["-x265-params", "log-level=none:pools=none"]);
                }
            }
            Backend::Nvenc => {
                cmd.args(["-tune", "ull", "-zerolatency", "1", "-delay", "0"]);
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
    profile: VideoProfile,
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
            profile,
            chroma,
            worker: None,
            #[cfg(any(windows, target_os = "linux"))]
            decoder: None,
        })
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
        self.worker = None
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
        let input = (pix.width, pix.height);
        if self.worker.as_ref().is_none_or(|w| w.input != input) {
            self.worker = Some(Encoder::start(
                self.backend,
                &self.profile,
                self.chroma,
                input,
            )?)
        }
        let data = self
            .worker
            .as_mut()
            .ok_or_else(err)?
            .push(pix)
            .inspect_err(|_| self.worker = None)?;
        Ok(AccessUnit {
            sequence: frame.sequence,
            keyframe: true,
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
        self.decode_with(unit.data, None)
    }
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
