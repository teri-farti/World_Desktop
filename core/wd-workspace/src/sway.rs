//! Sway desktop adapter for a tablet owned by the host. A guest workspace
//! always uses a different UID and never receives this socket or a uinput FD.
use serde_json::Value;
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    process::Command,
    sync::{Arc, Weak},
    time::Duration,
};
use wd_input::{Digitizer, Error, Input, SeatSink};
use wd_protocol::{Target, VideoProfile};
fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}
fn ipc(kind: u32, command: &str) -> io::Result<Value> {
    let mut stream =
        UnixStream::connect(std::env::var_os("SWAYSOCK").ok_or(io::ErrorKind::NotFound)?)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    stream.write_all(b"i3-ipc")?;
    stream.write_all(&(command.len() as u32).to_ne_bytes())?;
    stream.write_all(&kind.to_ne_bytes())?;
    stream.write_all(command.as_bytes())?;
    let mut head = [0; 14];
    stream.read_exact(&mut head)?;
    let len = u32::from_ne_bytes(head[6..10].try_into().map_err(|_| denied())?) as usize;
    if &head[..6] != b"i3-ipc" || head[10..] != kind.to_ne_bytes() || len > 16 * 1024 * 1024 {
        return Err(denied());
    }
    let mut result = vec![0; len];
    stream.read_exact(&mut result)?;
    serde_json::from_slice(&result).map_err(io::Error::other)
}
fn run(command: &str) -> io::Result<()> {
    let res = ipc(0, command)?;
    if res
        .as_array()
        .is_some_and(|r| !r.is_empty() && r.iter().all(|v| v["success"] == true))
    {
        Ok(())
    } else {
        Err(denied())
    }
}
fn safe(s: &str) -> bool {
    !s.is_empty()
        && s.len() < 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b))
}
pub fn outputs() -> io::Result<Vec<(u64, String)>> {
    let tree = ipc(4, "")?;
    Ok(tree["nodes"]
        .as_array()
        .ok_or_else(denied)?
        .iter()
        .filter_map(|v| {
            let name = v["name"].as_str()?;
            if v["type"] != "output" || !safe(name) || name.starts_with("__") {
                return None;
            }
            Some((v["id"].as_u64()?, name.into()))
        })
        .collect())
}
pub(super) struct Output {
    name: String,
    pub id: u64,
    width: u32,
    height: u32,
}
impl Output {
    pub fn create(p: &VideoProfile) -> io::Result<Arc<Self>> {
        let before = outputs()?;
        run("create_output")?;
        let mut added = Vec::new();
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(50));
            added = outputs()?
                .into_iter()
                .filter(|v| !before.contains(v))
                .collect();
            if !added.is_empty() {
                break;
            }
        }
        let [(id, name)] = added.as_slice() else {
            return Err(denied());
        };
        if name
            .strip_prefix("HEADLESS-")
            .and_then(|n| n.parse::<u32>().ok())
            .is_none()
        {
            return Err(denied());
        }
        let output = Arc::new(Self {
            name: name.clone(),
            id: *id,
            width: p.width,
            height: p.height,
        });
        run(&format!(
            "output {name} mode --custom {}x{}@{}Hz scale 1",
            p.width, p.height, p.fps
        ))?;
        output.check()?;
        Ok(output)
    }
    fn check(&self) -> io::Result<()> {
        if !outputs()?.contains(&(self.id, self.name.clone())) {
            return Err(denied());
        }
        Ok(())
    }
    pub fn monitor(self: &Arc<Self>) -> Monitor {
        Monitor(Arc::downgrade(self))
    }
}
impl Drop for Output {
    fn drop(&mut self) {
        if self.check().is_ok() {
            let _ = run(&format!("output {} disable", self.name));
        }
    }
}
pub struct Monitor(Weak<Output>);
impl Monitor {
    pub fn frame(&self) -> io::Result<wd_capture::Pixels> {
        let out = self.0.upgrade().ok_or_else(denied)?;
        out.check()?;
        let image = Command::new("grim")
            .args(["-t", "ppm", "-s", "1", "-o", &out.name, "-"])
            .output()?;
        if !image.status.success() {
            return Err(denied());
        }
        let (width, height) = (out.width, out.height);
        let prefix = format!("P6\n{width} {height}\n255\n");
        let bytes = image
            .stdout
            .strip_prefix(prefix.as_bytes())
            .ok_or_else(denied)?;
        if bytes.len() != (width * height * 3) as usize {
            return Err(denied());
        }
        let bgra = bytes
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[r, g, b]| [b, g, r, 255])
            .collect();
        out.check()?;
        Ok(wd_capture::Pixels {
            width,
            height,
            bgra,
        })
    }
    pub fn pen(self, display: u64) -> io::Result<PenSink> {
        let out = self.0.upgrade().ok_or_else(denied)?;
        let name = format!("WDpen{display:016x}");
        let pen = Digitizer::named(&name)?;
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(50));
            let devices = ipc(100, "")?;
            let ids: Vec<_> = devices
                .as_array()
                .ok_or_else(denied)?
                .iter()
                .filter(|v| v["name"] == name && v["type"] == "tablet_tool")
                .filter_map(|v| v["identifier"].as_str())
                .collect();
            if let [id] = ids.as_slice() {
                if !safe(id) {
                    return Err(denied());
                }
                out.check()?;
                run(&format!("input {id} map_to_output {}", out.name))?;
                return Ok(PenSink {
                    display,
                    output: self.0,
                    pen,
                });
            }
        }
        Err(io::ErrorKind::TimedOut.into())
    }
}
pub struct PenSink {
    display: u64,
    output: Weak<Output>,
    pen: Digitizer,
}
impl SeatSink for PenSink {
    fn focused(&self, target: &Target) -> bool {
        matches!(target,Target::VirtualDisplay(id) if *id==self.display)
            && self.output.strong_count() > 0
    }
    fn emit(&mut self, e: Input) -> Result<(), Error> {
        if matches!(
            e,
            Input::Mouse {
                dx: 0,
                dy: 0,
                buttons: 0
            }
        ) {
            return self.pen.release();
        }
        let output = self.output.upgrade().ok_or(Error::Disconnected)?;
        let status = ipc(3, "").map_err(|_| Error::Disconnected)?;
        if !status.as_array().is_some_and(|l| {
            l.iter()
                .any(|o| o["active"] == true && o["name"] == output.name)
        }) {
            return Err(Error::Denied);
        }
        match e {
            Input::Stylus(p) => self.pen.write(&p),
            Input::Pen {
                x,
                y,
                pressure,
                tilt,
                hover,
            } => self.pen.write(&wd_input::Pen {
                x,
                y,
                pressure,
                tilt,
                hover,
                eraser: false,
                barrel: false,
            }),
            _ => Err(Error::Denied),
        }
    }
}

#[derive(Default)]
pub struct WindowTransfer(Option<Saved>);
struct Saved {
    window: u64,
    pid: u64,
    from: u64,
    to: u64,
    geometry: Option<[i64; 4]>,
}
fn find(node: &Value, win: Option<u64>) -> Option<&Value> {
    if (node["type"] == "con" || node["type"] == "floating_con")
        && win.map_or_else(|| node["focused"] == true, |id| node["id"] == id)
        && node["pid"].as_u64().is_some()
    {
        return Some(node);
    }
    for key in ["nodes", "floating_nodes"] {
        if let Some(list) = node[key].as_array() {
            if let Some(w) = list.iter().find_map(|c| find(c, win)) {
                return Some(w);
            }
        }
    }
    None
}
fn display(tree: &Value, id: u64) -> io::Result<&Value> {
    tree["nodes"]
        .as_array()
        .and_then(|l| l.iter().find(|v| v["id"] == id && v["type"] == "output"))
        .ok_or_else(denied)
}
impl WindowTransfer {
    pub fn pid(&self) -> io::Result<u32> {
        let s = self.0.as_ref().ok_or_else(denied)?;
        let tree = ipc(4, "")?;
        if find(display(&tree, s.to)?, Some(s.window)).is_none_or(|v| v["pid"] != s.pid) {
            return Err(denied());
        }
        s.pid.try_into().map_err(|_| denied())
    }
    pub fn send(&mut self, from: u64, to: u64) -> io::Result<u64> {
        let tree = ipc(4, "")?;
        if self
            .0
            .as_ref()
            .is_some_and(|s| find(&tree, Some(s.window)).is_none_or(|v| v["pid"] != s.pid))
        {
            self.0 = None;
        }
        if self.0.is_some() || from == to {
            return Err(denied());
        }
        let node = find(display(&tree, from)?, None).ok_or_else(denied)?;
        let window = node["id"].as_u64().ok_or_else(denied)?;
        let pid = node["pid"].as_u64().ok_or_else(denied)?;
        let target = display(&tree, to)?["name"]
            .as_str()
            .filter(|s| safe(s) && s.starts_with("HEADLESS-"))
            .ok_or_else(denied)?;
        let geometry = if node["type"] == "floating_con" {
            let r = &node["rect"];
            Some([
                r["x"].as_i64().ok_or_else(denied)?,
                r["y"].as_i64().ok_or_else(denied)?,
                r["width"].as_i64().ok_or_else(denied)?,
                r["height"].as_i64().ok_or_else(denied)?,
            ])
        } else {
            None
        };
        run(&format!(
            "[con_id={window}] move container to output {target}"
        ))?;
        self.0 = Some(Saved {
            window,
            pid,
            from,
            to,
            geometry,
        });
        Ok(window)
    }
    pub fn restore(&mut self) -> io::Result<u64> {
        let s = self.0.as_ref().ok_or_else(denied)?;
        let tree = ipc(4, "")?;
        let win = s.window;
        if find(display(&tree, s.to)?, Some(win)).is_none_or(|v| v["pid"] != s.pid) {
            self.0 = None;
            return Err(denied());
        }
        let name = display(&tree, s.from)?["name"]
            .as_str()
            .filter(|s| safe(s))
            .ok_or_else(denied)?;
        let mut cmd = format!("[con_id={win}] move container to output {name}");
        if let Some([x, y, w, h]) = s.geometry {
            cmd.push_str(&format!(
                ", resize set width {w} px height {h} px, move absolute position {x} px {y} px"
            ));
        }
        run(&cmd)?;
        self.0 = None;
        Ok(win)
    }
}
#[test]
fn filter_ipc_names() {
    assert!(safe("HEADLESS-1") && safe("1234:10:WDpen"));
    assert!(!safe("*") && !safe("HDMI-A-1, exec bad") && !safe("DP-1\n"));
}
