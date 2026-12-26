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
}
impl Desktop {
    pub fn new(profile: wd_protocol::VideoProfile) -> io::Result<Self> {
        profile.validate()?;
        Ok(Self {
            profile,
            child: None,
            sequence: 0,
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
        self.child = Some(
            c.args([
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
            .spawn()?,
        );
        Ok(())
    }
    fn next_frame(&mut self) -> io::Result<Frame<Pixels>> {
        let p = &self.profile;
        let start = Instant::now();
        let mut bgra = vec![0; (p.width * p.height * 4) as usize];
        self.child
            .as_mut()
            .and_then(|c| c.stdout.as_mut())
            .ok_or(io::ErrorKind::NotConnected)?
            .read_exact(&mut bgra)?;
        self.sequence += 1;
        Ok(Frame {
            sequence: self.sequence,
            start,
            ready: Instant::now(),
            surface: Pixels {
                width: p.width,
                height: p.height,
                bgra,
            },
        })
    }
    fn stop(&mut self) {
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
