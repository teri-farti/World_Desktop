use super::*;
use std::{
    io::{self, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc::{sync_channel, SyncSender},
};
use wd_capture::linux::SeatFeed;
use wd_input::{Error, Input, SeatSink};
use wd_protocol::Target;
pub struct Native {
    name: String,
    p: VideoProfile,
    backend: DisplayBackend,
    uid: Option<u32>,
    gid: Option<u32>,
    output: std::sync::Mutex<Option<std::sync::Arc<super::sway::Output>>>,
    transfer: WindowTransfer,
    child: Option<Child>,
    feed: Option<SeatFeed>,
    writer: Option<SyncSender<String>>,
    audio: Option<wd_audio::SeatBus>,
}
fn checked(cmd: &mut Command) -> io::Result<()> {
    if cmd.status()?.success() {
        Ok(())
    } else {
        Err(io::Error::other("seat command rejected"))
    }
}
impl Native {
    pub fn create(backend: DisplayBackend, p: VideoProfile, name: String) -> io::Result<Self> {
        if backend == DisplayBackend::IddCx {
            return Err(io::ErrorKind::Unsupported.into());
        }
        Ok(Self {
            name,
            p,
            backend,
            uid: None,
            gid: None,
            output: Default::default(),
            transfer: Default::default(),
            child: None,
            feed: None,
            writer: None,
            audio: None,
        })
    }
    fn output(&self) -> io::Result<std::sync::Arc<super::sway::Output>> {
        if self.uid.is_some() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let mut slot = self.output.lock().map_err(|_| io::ErrorKind::BrokenPipe)?;
        if let Some(output) = slot.as_ref() {
            return Ok(output.clone());
        }
        let output = super::sway::Output::create(&self.p)?;
        *slot = Some(output.clone());
        Ok(output)
    }
    pub fn monitor(&self) -> io::Result<Monitor> {
        Ok(self.output()?.monitor())
    }
    pub fn source(&self) -> io::Result<u64> {
        Ok(self.output()?.id)
    }
    pub fn isolate(&mut self, sandbox: GuestSandbox) -> io::Result<()> {
        if self
            .output
            .get_mut()
            .map_err(|_| io::ErrorKind::BrokenPipe)?
            .is_some()
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let GuestSandbox::LinuxNamespace { uid, slice } = sandbox else {
            return Err(io::ErrorKind::Unsupported.into());
        };
        let entry = Command::new("getent")
            .args(["passwd", &uid.to_string()])
            .output()?;
        let passwd = String::from_utf8_lossy(&entry.stdout);
        let user = passwd.split(':').next().unwrap_or_default();
        let owner = Command::new("id").arg("-u").output()?;
        let gid = passwd
            .split(':')
            .nth(3)
            .and_then(|n| n.parse::<u32>().ok())
            .filter(|g| *g != 0)
            .ok_or(io::ErrorKind::PermissionDenied)?;
        let groups = Command::new("id").args(["-G", user]).output()?;
        if !groups.status.success()
            || String::from_utf8_lossy(&groups.stdout).trim() != gid.to_string()
            || uid == 0
            || !entry.status.success()
            || !owner.status.success()
            || String::from_utf8_lossy(&owner.stdout).trim() == uid.to_string()
            || slice != "worlddesktop.slice"
            || !user.starts_with("wd-seat-")
            || !passwd.trim().ends_with("/nologin")
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.gid = Some(gid);
        self.uid = Some(uid);
        Ok(())
    }
    fn command(&self, app: &Path) -> io::Result<Command> {
        let uid = self.uid.ok_or(io::ErrorKind::PermissionDenied)?;
        let mut cmd = Command::new("systemd-run");
        cmd.args([
            "--collect",
            "--quiet",
            "--pipe",
            "--wait",
            "--gid",
            &self.gid.ok_or(io::ErrorKind::PermissionDenied)?.to_string(),
            "--service-type=exec",
            "--slice=worlddesktop.slice",
            "--unit",
            &self.name,
            "--uid",
            &uid.to_string(),
        ]);
        for property in [
            "PrivateUsers=yes",
            "TimeoutStopSec=5s",
            "TasksMax=256",
            "MemoryMax=4G",
            "PrivateTmp=yes",
            "PrivateNetwork=yes",
            "PrivateDevices=yes",
            "ProtectHome=yes",
            "ProtectSystem=strict",
            "ProtectProc=invisible",
            "ProtectKernelTunables=yes",
            "ProtectControlGroups=yes",
            "NoNewPrivileges=yes",
            "RestrictSUIDSGID=yes",
            "CapabilityBoundingSet=",
            "RestrictAddressFamilies=AF_UNIX",
            "UMask=0077",
            "RuntimeDirectoryMode=0700",
            "InaccessiblePaths=-/run/user -/run/dbus -/run/systemd/private -/run/docker.sock",
        ] {
            cmd.arg(format!("--property={property}"));
        }
        cmd.args([
            format!("--property=RuntimeDirectory={}", self.name),
            format!("--setenv=XDG_RUNTIME_DIR=/run/{}", self.name),
            format!("--setenv=HOME=/run/{}", self.name),
            "--setenv=LIBGL_ALWAYS_SOFTWARE=1".into(),
        ]);
        let p = &self.p;
        let backend = if self.backend == DisplayBackend::Gamescope {
            "gamescope"
        } else {
            "weston"
        };
        cmd.args([
            "--",
            "/usr/bin/python3",
            "-I",
            "-u",
            "-c",
            include_str!("../../../drivers/linux-seat/broker.py"),
            backend,
            &p.width.to_string(),
            &p.height.to_string(),
            &p.fps.to_string(),
            include_str!("../../../drivers/linux-seat/worker.py"),
        ])
        .arg(app)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
        Ok(cmd)
    }
    pub(super) fn audio(&self) -> io::Result<wd_audio::SeatBus> {
        self.audio
            .clone()
            .filter(|_| self.feed.as_ref().is_some_and(SeatFeed::live))
            .ok_or(io::ErrorKind::NotConnected.into())
    }
    pub(super) fn uid(&self) -> Option<u32> {
        self.uid
    }
    pub(super) fn channel(&self, seat: WorkspaceId) -> io::Result<(SeatFeed, GuestSink)> {
        let feed = self
            .feed
            .as_ref()
            .filter(|f| f.live())
            .ok_or(io::ErrorKind::NotConnected)?
            .clone();
        let writer = self.writer.clone().ok_or(io::ErrorKind::NotConnected)?;
        Ok((feed.clone(), GuestSink { seat, feed, writer }))
    }
    pub fn launch(&mut self, app: &Path) -> io::Result<()> {
        if self.child.is_some() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        self.child = Some(self.command(app)?.spawn()?);
        let init = (|| {
            let child = self.child.as_mut().ok_or(io::ErrorKind::NotConnected)?;
            let mut input = child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
            let out = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
            let (tx, rx) = sync_channel::<String>(256);
            let audio = wd_audio::SeatBus::new(tx.clone());
            self.audio = Some(audio.clone());
            let feed = SeatFeed::from_reader(
                SeatReader {
                    out,
                    audio,
                    left: 0,
                },
                &self.p,
            )?;
            std::thread::Builder::new()
                .name("seat-input".into())
                .spawn(move || {
                    for event in rx {
                        if input.write_all(event.as_bytes()).is_err() {
                            break;
                        }
                    }
                })?;
            self.writer = Some(tx);
            feed.wait_ready()?;
            self.feed = Some(feed);
            Ok(())
        })();
        if init.is_err() {
            let _ = self.stop();
        }
        init
    }
    pub fn stop(&mut self) -> io::Result<()> {
        self.output
            .get_mut()
            .map_err(|_| io::ErrorKind::BrokenPipe)?
            .take();
        self.writer = None;
        self.audio = None;
        self.feed = None;
        if let Some(child) = self.child.as_mut() {
            if child.try_wait()?.is_none() {
                if let Err(e) = checked(Command::new("systemctl").args(["stop", &self.name])) {
                    if child.try_wait()?.is_none() {
                        return Err(e);
                    }
                }
            }
            child.wait()?;
        }
        self.child = None;
        Ok(())
    }
    pub fn move_window(&mut self, from: u64) -> io::Result<()> {
        let to = self.source()?;
        self.transfer.send(from, to).map(|_| ())
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
/// Bounded broker records. Only video bytes reach SeatFeed.
struct SeatReader<R> {
    out: R,
    audio: wd_audio::SeatBus,
    left: usize,
}
impl<R: std::io::Read> std::io::Read for SeatReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.left == 0 {
            let mut header = [0; 3];
            self.out.read_exact(&mut header)?;
            let n = u16::from_be_bytes([header[1], header[2]]) as usize;
            match (header[0], n) {
                (b'V', 1..=65535) => self.left = n,
                (b'A', 1920) => {
                    let mut raw = [0; 1920];
                    self.out.read_exact(&mut raw)?;
                    let samples = raw.as_chunks::<2>().0;
                    let pcm: [f32; 960] =
                        std::array::from_fn(|i| i16::from_le_bytes(samples[i]) as f32 / 32768.);
                    self.audio.capture(&pcm);
                }
                _ => return Err(io::ErrorKind::InvalidData.into()),
            }
        }
        let n = self.left.min(buf.len());
        let read = self.out.read(&mut buf[..n])?;
        self.left -= read;
        Ok(read)
    }
}
pub struct GuestSink {
    seat: WorkspaceId,
    feed: SeatFeed,
    writer: SyncSender<String>,
}

// PC set 1 to evdev. The Xorg evdev keymap starts at X keycode 8.
fn xkey(scan: u16) -> Result<u16, Error> {
    let code = match scan {
        1..=0x53 | 0x56..=0x58 => scan,
        0x11c => 96,
        0x11d => 97,
        0x135 => 98,
        0x137 => 99,
        0x138 => 100,
        0x147 => 102,
        0x148 => 103,
        0x149 => 104,
        0x14b => 105,
        0x14d => 106,
        0x14f => 107,
        0x150 => 108,
        0x151 => 109,
        0x152 => 110,
        0x153 => 111,
        0x15b => 125,
        0x15c => 126,
        0x15d => 127,
        _ => return Err(Error::Denied),
    };
    Ok(code + 8)
}
impl SeatSink for GuestSink {
    fn focused(&self, target: &Target) -> bool {
        matches!(target,Target::Workspace(id) if *id==self.seat) && self.feed.live()
    }
    fn emit(&mut self, event: Input) -> Result<(), Error> {
        if !self.feed.live() {
            return Err(Error::Disconnected);
        }
        let record = match event {
            Input::Key { scan, down } => format!("K {} {}\n", xkey(scan)?, u8::from(down)),
            Input::Mouse { dx, dy, buttons } if buttons & !31 == 0 => {
                format!("M {dx} {dy} {buttons}\n")
            }
            _ => return Err(Error::Denied),
        };
        self.writer
            .try_send(record)
            .map_err(|_| Error::Disconnected)
    }
}
#[test]
fn guest_keycodes() {
    assert_eq!(xkey(0x1e), Ok(38));
    assert_eq!(xkey(0x11d), Ok(105));
    assert_eq!(xkey(0x153), Ok(119));
    assert_eq!(xkey(0xffff), Err(Error::Denied));
}
