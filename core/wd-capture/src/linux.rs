use super::*;
use std::{
    io::{self, Read},
    process::{Child, Command, Stdio},
};
/// Physical/virtual IDs are PipeWire node IDs authorized by the portal or seat.
/// X11 window IDs are accepted only on an explicit DISPLAY.
pub struct Desktop {
    profile: wd_protocol::VideoProfile,
    child: Option<Child>,
    sequence: u64,
    feed: Option<SeatFeed>,
    output: Option<Box<dyn Fn() -> io::Result<Pixels> + Send>>,
}
impl Desktop {
    pub fn new(profile: wd_protocol::VideoProfile) -> io::Result<Self> {
        profile.validate()?;
        Ok(Self {
            profile,
            child: None,
            sequence: 0,
            feed: None,
            output: None,
        })
    }
}
impl Capture for Desktop {
    type Surface = Pixels;
    type Error = io::Error;
    fn start(&mut self, target: Target) -> io::Result<()> {
        self.stop();
        let p = &self.profile;
        let mut c = Command::new("gst-launch-1.0");
        c.arg("-q");
        match target {
            Target::Window(id) | Target::Game(id)
                if id != 0 && std::env::var_os("DISPLAY").is_some() =>
            {
                c.args(["ximagesrc", "use-damage=false", &format!("xid={id}")]);
            }
            Target::Physical(id) | Target::VirtualDisplay(id)
                if id != 0 && id < u32::MAX as u64 =>
            {
                c.args(["pipewiresrc", &format!("path={id}"), "do-timestamp=true"]);
            }
            _ => return Err(io::ErrorKind::PermissionDenied.into()),
        }
        let caps = format!(
            "video/x-raw,format=BGRA,width={},height={},framerate={}/1",
            p.width, p.height, p.fps
        );
        let mut child = c
            .args([
                "!",
                "queue",
                "leaky=downstream",
                "max-size-buffers=1",
                "!",
                "videoconvert",
                "!",
                "videoscale",
                "!",
                "videorate",
                "!",
                &caps,
                "!",
                "fdsink",
                "fd=1",
                "sync=false",
            ])
            .stdout(Stdio::piped())
            .stdin(Stdio::null())
            .spawn()?;
        let stream = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::from(io::ErrorKind::BrokenPipe));
        self.child = Some(child);
        self.sequence = 0;
        // Reuse the bounded latest-frame reader. A stalled GStreamer pipe
        // must not pin the session thread indefinitely.
        match stream.and_then(|out| SeatFeed::from_reader(out, p)) {
            Ok(feed) => {
                self.feed = Some(feed);
                Ok(())
            }
            Err(e) => {
                self.stop();
                Err(e)
            }
        }
    }
    fn next_frame(&mut self) -> io::Result<Frame<Pixels>> {
        if let Some(output) = &self.output {
            let start = Instant::now();
            let surface = output()?;
            self.sequence += 1;
            return Ok(Frame {
                sequence: self.sequence,
                start,
                ready: Instant::now(),
                surface,
            });
        }
        if let Some(feed) = &self.feed {
            let frame = feed.next(self.sequence, Duration::from_secs(3), self.child.is_some())?;
            self.sequence = frame.sequence;
            return Ok(frame);
        }
        Err(io::ErrorKind::NotConnected.into())
    }
    fn stop(&mut self) {
        self.output = None;
        self.feed = None;
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
impl Drop for Desktop {
    fn drop(&mut self) {
        self.stop()
    }
}
use std::{
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

/// The frame size is fixed by the local host before a guest starts. No guest
/// length fields, filenames or display identifiers are parsed on the host.
#[derive(Clone)]
pub struct SeatFeed(Arc<Feed>);
struct Feed {
    current: Mutex<Option<Frame<Pixels>>>,
    ready: Condvar,
    closed: std::sync::atomic::AtomicBool,
}
impl SeatFeed {
    pub fn from_reader(
        mut stream: impl Read + Send + 'static,
        profile: &wd_protocol::VideoProfile,
    ) -> io::Result<Self> {
        profile.validate()?;
        let (width, height) = (profile.width, profile.height);
        let shared = Arc::new(Feed {
            current: Mutex::new(None),
            ready: Condvar::new(),
            closed: Default::default(),
        });
        let sink = Arc::downgrade(&shared);
        std::thread::spawn(move || {
            for sequence in 1u64.. {
                let start = Instant::now();
                let mut bgra = vec![0; (width * height * 4) as usize];
                let status = stream.read_exact(&mut bgra);
                let Some(feed) = sink.upgrade() else { break };
                let Ok(mut slot) = feed.current.lock() else {
                    break;
                };
                if status.is_err() {
                    feed.closed
                        .store(true, std::sync::atomic::Ordering::Release);
                    feed.ready.notify_all();
                    break;
                }
                *slot = Some(Frame {
                    sequence,
                    start,
                    ready: Instant::now(),
                    surface: Pixels {
                        width,
                        height,
                        bgra,
                    },
                });
                feed.ready.notify_all();
            }
        });
        Ok(Self(shared))
    }
    pub fn live(&self) -> bool {
        !self.0.closed.load(std::sync::atomic::Ordering::Acquire)
    }
    pub fn wait_ready(&self) -> io::Result<()> {
        self.next(0, Duration::from_secs(20), false).map(|_| ())
    }
    fn next(&self, last: u64, timeout: Duration, exclusive: bool) -> io::Result<Frame<Pixels>> {
        let g = self
            .0
            .current
            .lock()
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        let (mut slot, wait) = self
            .0
            .ready
            .wait_timeout_while(g, timeout, |f| {
                self.live() && f.as_ref().is_none_or(|v| v.sequence <= last)
            })
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        if wait.timed_out() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        if exclusive {
            return slot
                .take()
                .filter(|v| v.sequence > last)
                .ok_or(io::ErrorKind::UnexpectedEof.into());
        }
        let f = slot
            .as_ref()
            .filter(|v| v.sequence > last)
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        Ok(Frame {
            sequence: f.sequence,
            start: f.start,
            ready: f.ready,
            surface: f.surface.clone(),
        })
    }
}
impl Desktop {
    pub fn attach_output(&mut self, provider: impl Fn() -> io::Result<Pixels> + Send + 'static) {
        self.stop();
        self.sequence = 0;
        self.output = Some(Box::new(provider));
    }
    pub fn attach(&mut self, feed: SeatFeed) {
        self.stop();
        self.sequence = 0;
        self.feed = Some(feed);
    }
}
#[test]
fn truncated_seat_frame_is_not_delivered() {
    use wd_protocol::{Codec, VideoProfile};
    let p = VideoProfile {
        width: 64,
        height: 64,
        codec: Codec::H264,
        fps: 60,
        max_kbps: 4000,
        adaptive: false,
    };
    let f = SeatFeed::from_reader(io::Cursor::new(vec![1u8; 64 * 64 * 4 + 10]), &p).unwrap();
    let mut capture = Desktop::new(p).unwrap();
    capture.attach(f);
    assert_eq!(capture.next_frame().unwrap().sequence, 1);
    assert!(capture.next_frame().is_err());
}
