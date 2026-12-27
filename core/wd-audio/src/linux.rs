//! PipeWire clients run outside the RT callback. No seat ever opens a
//! connection to the owner's PipeWire or Pulse server.
use crate::{
    device::{Edge, SeatTap},
    Port,
};
use serde_json::Value;
use std::{
    io::{self, Read, Write},
    process::{Child, Command, Stdio},
    sync::{mpsc::SyncSender, Arc, Mutex},
    thread,
    time::Duration,
};

fn run(program: &str, args: &[&str]) -> io::Result<String> {
    let out = Command::new(program).args(args).output()?;
    if !out.status.success() {
        return Err(io::Error::other(format!("{program} unavailable")));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}
// Hold an X connection for the entire grant. DestroyNotify invalidates the
// original XID even when another application immediately reuses the number.
pub struct WindowWatch {
    child: Child,
    pub pid: u32,
}
impl WindowWatch {
    pub fn open(hwnd: u64) -> io::Result<Self> {
        use std::io::{BufRead, BufReader};
        const WATCH: &str = r#"
from Xlib import display, X
from Xlib.ext import res
import sys
d=display.Display()
wid=int(sys.argv[1])
w=d.create_resource_object("window",wid)
w.change_attributes(event_mask=X.StructureNotifyMask)
w.get_attributes()
r=d.res_query_client_ids([{"client":wid,"mask":2}])
print(r.ids[0].value[0],flush=True)
while d.next_event().type != X.DestroyNotify:
    pass
"#;
        let child = Command::new("python3")
            .args(["-I", "-c", WATCH, &hwnd.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut watch = Self { child, pid: 0 };
        let mut first = String::new();
        BufReader::new(watch.child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?)
            .read_line(&mut first)?;
        watch.pid = first
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|v| *v != 0)
            .ok_or(io::ErrorKind::NotFound)?;
        Ok(watch)
    }
    pub fn live(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}
impl Drop for WindowWatch {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn node(pid: u32, pw: bool) -> io::Result<(u64, Option<u64>)> {
    let dump = if pw {
        run("pw-dump", &[])?
    } else {
        run("pactl", &["-f", "json", "list", "sink-inputs"])?
    };
    let entries: Vec<Value> = serde_json::from_str(&dump)?;
    for item in entries {
        let props = if pw {
            &item["info"]["props"]
        } else {
            &item["properties"]
        };
        if pw && props["media.class"] != "Stream/Output/Audio" {
            continue;
        }
        let p = &props["application.process.id"];
        if p.as_u64() == Some(pid.into()) || p.as_str() == Some(&pid.to_string()) {
            let id = if pw {
                &props["object.serial"]
            } else {
                &item["index"]
            };
            if let Some(id) = id.as_u64() {
                return Ok((id, item["sink"].as_u64()));
            }
        }
    }
    Err(io::ErrorKind::NotFound.into())
}
fn command(port: &Port, ch: usize, pw: bool) -> io::Result<Command> {
    let capture = !matches!(port, Port::Speakers | Port::Inject(_));
    let mut c = Command::new(if pw { "pw-cat" } else { "pacat" });
    c.arg(if capture { "--record" } else { "--playback" })
        .arg(format!("--channels={ch}"))
        .arg("--rate=48000");
    if pw {
        c.args(["--latency=120/48000", "--format=f32"]);
        let mut props = "node.dont-reconnect=true node.dont-fallback=true".to_owned();
        match port {
            Port::System => props.push_str(" stream.capture.sink=true"),
            Port::Process(pid) => {
                c.arg(format!("--target={}", node(*pid, true)?.0));
                props.push_str(" stream.monitor=true");
            }
            Port::Inject(id) => {
                c.arg(format!("--target={id}"));
            }
            _ => {}
        }
        c.arg(format!("--properties={{ {props} }}")).arg("-");
    } else {
        c.args(["--raw", "--latency-msec=5", "--format=float32le"]);
        match port {
            Port::System => {
                c.arg(format!(
                    "--device={}.monitor",
                    run("pactl", &["get-default-sink"])?
                ));
            }
            Port::Process(pid) => {
                let (stream, index) = node(*pid, false)?;
                let index = index.ok_or(io::ErrorKind::NotFound)?;
                let sinks: Vec<Value> =
                    serde_json::from_str(&run("pactl", &["-f", "json", "list", "sinks"])?)?;
                let name = sinks
                    .iter()
                    .find(|s| s["index"].as_u64() == Some(index))
                    .and_then(|s| s["name"].as_str())
                    .ok_or(io::ErrorKind::NotFound)?;
                c.arg(format!("--device={name}.monitor"))
                    .arg(format!("--monitor-stream={stream}"));
            }
            Port::Inject(id) => {
                c.arg(format!("--device={id}"));
            }
            _ => {}
        }
    }
    c.stdin(if capture {
        Stdio::null()
    } else {
        Stdio::piped()
    })
    .stdout(if capture {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    Ok(c)
}
pub struct VirtualMic {
    sink: String,
    modules: Vec<u32>,
}
impl VirtualMic {
    pub fn create(label: &str) -> io::Result<Self> {
        if label.is_empty() || !label.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut mic = Self {
            sink: format!("wd_in_{label}"),
            modules: Vec::new(),
        };
        for args in [
            vec![
                "load-module".into(),
                "module-null-sink".into(),
                format!("sink_name={}", mic.sink),
                "channels=1".into(),
                "rate=48000".into(),
            ],
            vec![
                "load-module".into(),
                "module-remap-source".into(),
                format!("master={}.monitor", mic.sink),
                format!("source_name=wd_mic_{label}"),
            ],
        ] {
            let id = run(
                "pactl",
                &args.iter().map(String::as_str).collect::<Vec<_>>(),
            )?;
            mic.modules.push(id.parse().map_err(io::Error::other)?);
        }
        Ok(mic)
    }
    pub fn inject(&self) -> Port {
        Port::Inject(self.sink.clone())
    }
}
impl Drop for VirtualMic {
    fn drop(&mut self) {
        for id in self.modules.iter().rev() {
            let _ = run("pactl", &["unload-module", &id.to_string()]);
        }
    }
}

#[derive(Clone)]
pub struct SeatBus {
    sinks: Arc<Mutex<Vec<SeatTap>>>,
    mic: SyncSender<String>,
}
impl SeatBus {
    pub fn new(mic: SyncSender<String>) -> Self {
        Self {
            sinks: Default::default(),
            mic,
        }
    }
    pub fn capture(&self, pcm: &[f32]) {
        if let Ok(mut sinks) = self.sinks.lock() {
            sinks.retain_mut(|tap| tap.write(pcm))
        }
    }
}
#[cfg(native_pipewire)]
mod native {
    use super::*;
    use std::ffi::{c_char, c_void, CString};
    type Callback = unsafe extern "C" fn(*mut c_void, *mut f32, u32, bool);
    extern "C" {
        fn wd_pw_open(
            ch: u32,
            input: bool,
            sink: bool,
            target: *const c_char,
            callback: Callback,
            ctx: *mut c_void,
        ) -> *mut c_void;
        fn wd_pw_close(device: *mut c_void);
        fn wd_pw_state(device: *mut c_void) -> i32;
    }
    unsafe extern "C" fn pcm(ctx: *mut c_void, ptr: *mut f32, frames: u32, input: bool) {
        let e = &mut *ctx.cast::<Edge>();
        let len = frames as usize * e.channels;
        if input {
            e.record(std::slice::from_raw_parts(ptr, len))
        } else {
            e.render(std::slice::from_raw_parts_mut(ptr, len))
        }
    }
    pub(crate) struct Native {
        handle: *mut c_void,
        _edge: Box<Edge>,
    }
    impl Native {
        pub fn open(port: &Port, edge: &mut Box<Edge>) -> io::Result<*mut c_void> {
            let target = match port {
                Port::Process(pid) => node(*pid, true)?.0.to_string(),
                Port::Inject(id) => id.clone(),
                _ => String::new(),
            };
            let target = CString::new(target)?;
            let capture = !matches!(port, Port::Speakers | Port::Inject(_));
            let handle = unsafe {
                wd_pw_open(
                    edge.channels as u32,
                    capture,
                    matches!(port, Port::System),
                    target.as_ptr(),
                    pcm,
                    std::ptr::from_mut(&mut **edge).cast(),
                )
            };
            if handle.is_null() {
                return Err(io::ErrorKind::NotConnected.into());
            }
            Ok(handle)
        }
        pub fn attach(port: &Port, edge: Edge) -> Result<Self, Box<Edge>> {
            let mut edge = Box::new(edge);
            match Self::open(port, &mut edge) {
                Ok(handle) => Ok(Self {
                    handle,
                    _edge: edge,
                }),
                Err(_) => Err(edge),
            }
        }
        pub fn live(&self) -> bool {
            unsafe { wd_pw_state(self.handle) > 0 }
        }
    }
    impl Drop for Native {
        fn drop(&mut self) {
            // Stop the data loop before releasing its callback context.
            unsafe { wd_pw_close(self.handle) }
        }
    }
}
pub(crate) enum Stream {
    #[cfg(native_pipewire)]
    PipeWire(native::Native),
    Child(Child),
    Guest,
    Mic(SeatBus, rtrb::Consumer<f32>),
}
impl Stream {
    pub fn open(port: Port, mut edge: Edge) -> io::Result<Self> {
        let ch = edge.channels;
        if let Port::Guest(bus, mic) = port {
            if mic {
                return Ok(Self::Mic(bus, edge.playback));
            }
            if !matches!(ch, 2 | 6 | 8) {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            bus.sinks
                .lock()
                .map_err(|_| io::ErrorKind::BrokenPipe)?
                .push(SeatTap {
                    ch,
                    tx: edge.capture,
                });
            return Ok(Self::Guest);
        }
        if matches!(port, Port::Loopback(_)) {
            return Err(io::ErrorKind::Unsupported.into());
        }
        #[cfg(native_pipewire)]
        {
            edge = match native::Native::attach(&port, edge) {
                Ok(device) => return Ok(Self::PipeWire(device)),
                Err(edge) => *edge,
            };
        }
        let mut child = command(&port, ch, true)
            .and_then(|mut c| c.spawn())
            .or_else(|_| command(&port, ch, false)?.spawn())?;
        thread::sleep(Duration::from_millis(30));
        if child.try_wait()?.is_some() {
            child = command(&port, ch, false)?.spawn()?;
        }
        let mut rx = child.stdout.take();
        let mut tx = child.stdin.take();
        thread::spawn(move || {
            let mut pcm = vec![0.; 120 * ch];
            let mut raw = vec![0; pcm.len() * 4];
            loop {
                if let Some(rx) = &mut rx {
                    if rx.read_exact(&mut raw).is_err() {
                        break;
                    }
                    for (s, b) in pcm.iter_mut().zip(raw.as_chunks::<4>().0) {
                        *s = f32::from_le_bytes(*b)
                    }
                    edge.record(&pcm);
                } else if let Some(tx) = &mut tx {
                    if edge.playback.slots() < pcm.len() {
                        if edge.playback.is_abandoned() {
                            break;
                        }
                        thread::sleep(Duration::from_micros(500));
                        continue;
                    }
                    edge.render(&mut pcm);
                    for (s, b) in pcm.iter().zip(raw.as_chunks_mut::<4>().0) {
                        b.copy_from_slice(&s.to_le_bytes())
                    }
                    if tx.write_all(&raw).is_err() {
                        break;
                    }
                }
            }
        });
        Ok(Self::Child(child))
    }
    pub fn tick(&mut self) -> io::Result<()> {
        match self {
            #[cfg(native_pipewire)]
            Self::PipeWire(p) if !p.live() => return Err(io::ErrorKind::BrokenPipe.into()),
            Self::Child(c) => {
                if c.try_wait()?.is_some() {
                    return Err(io::ErrorKind::BrokenPipe.into());
                }
            }
            Self::Mic(bus, rx) => {
                while rx.slots() >= 120 {
                    use std::fmt::Write;
                    let mut line = String::from("A ");
                    for _ in 0..120 {
                        let sample = (rx.pop().unwrap_or_default().clamp(-1., 1.) * 32767.) as i16;
                        let _ = write!(line, "{:04x}", sample.to_be() as u16);
                    }
                    line.push('\n');
                    bus.mic
                        .try_send(line)
                        .map_err(|_| io::ErrorKind::BrokenPipe)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        if let Self::Child(c) = self {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
#[test]
fn separate_namespaces_do_not_share_samples() {
    let (a, _) = std::sync::mpsc::sync_channel(4);
    let (b, _) = std::sync::mpsc::sync_channel(4);
    let first = SeatBus::new(a);
    let second = SeatBus::new(b);
    let mut one = crate::Device::open(Port::Guest(first.clone(), false), 2).unwrap();
    let two = crate::Device::open(Port::Guest(second, false), 2).unwrap();
    let mut pcm = [0.; 960];
    pcm[0] = 0.2;
    first.capture(&pcm);
    assert_eq!(one.input.pop().unwrap(), 0.2);
    assert_eq!(two.input.slots(), 0);
}
