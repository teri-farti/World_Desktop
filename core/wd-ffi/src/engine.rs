use serde_json::json;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, LazyLock, Mutex, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use wd_crypto::{HostPin, Identity, SystemVault, Trust};
use wd_net::{Listener, NetworkStats, Socket};
use wd_protocol::*;
use wd_session::{Credential, Host, Message, Peer, SessionManager};
use zeroize::Zeroizing;
pub type ResultOf<T> = Result<T, String>;
pub fn error(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}
pub fn bytes<const N: usize>(s: &str) -> ResultOf<[u8; N]> {
    let mut b = [0; N];
    hex::decode_to_slice(s, &mut b).map_err(|_| "Invalid identifier")?;
    Ok(b)
}
pub type Manager = Host<Box<dyn wd_input::GamepadBackend>, wd_audit::Journal<SystemVault>>;
static INBOX: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);
static HOST: Mutex<Option<Manager>> = Mutex::new(None);
pub static TRUST: Mutex<Trust<SystemVault>> = Mutex::new(Trust(SystemVault));
pub static DEVICE: OnceLock<Identity> = OnceLock::new();
pub fn identity() -> ResultOf<&'static Identity> {
    let mut trust = TRUST.lock().map_err(error)?;
    if DEVICE.get().is_none() {
        let _ = DEVICE.set(trust.identity().map_err(error)?);
    }
    DEVICE.get().ok_or("Device unavailable".into())
}
pub fn host<T>(f: impl FnOnce(&mut Manager) -> ResultOf<T>) -> ResultOf<T> {
    let mut h = HOST.lock().map_err(error)?;
    f(h.as_mut().ok_or("Host is stopped")?)
}
pub fn emit(event: serde_json::Value) {
    #[cfg(feature = "bridge")]
    if let Ok(mut sinks) = SINKS.lock() {
        sinks.retain(|s| s.add(event.to_string()).is_ok())
    }
    #[cfg(not(feature = "bridge"))]
    drop(event);
}
#[cfg(feature = "bridge")]
pub static SINKS: Mutex<Vec<crate::frb_generated::StreamSink<String>>> = Mutex::new(Vec::new());
pub fn changed() {
    if let Ok(state) = host(|h| Ok(h.indicators())) {
        emit(json!({"connections":state}));
    }
}
pub fn start(path: String, pin: String) -> ResultOf<()> {
    let pin = Zeroizing::new(pin);
    let id = identity()?.id;
    let mut service = HOST.lock().map_err(error)?;
    if service.is_some() {
        return Err("Already running".into());
    }
    let path = std::path::PathBuf::from(path);
    if !path.is_absolute() {
        return Err("Use an owner-private absolute audit path".into());
    }
    let journal = wd_audit::Journal::open(&path, SystemVault).map_err(error)?;
    *INBOX.lock().map_err(error)? = path.parent().map(|p| p.join("inbox"));
    let pin = HostPin::new(pin.as_bytes()).map_err(error)?;
    let pads = backend()?;
    *service = Some(Host::new(id, pin, pads, journal));
    static WATCH: std::sync::Once = std::sync::Once::new();
    WATCH.call_once(|| {
        thread::spawn(|| loop {
            thread::sleep(Duration::from_millis(100));
            if let Ok(true) = host(|h| {
                let before = h.indicators().len();
                h.watchdog(Instant::now(), wd_session::now_ms());
                Ok(before != h.indicators().len())
            }) {
                changed()
            }
        });
    });
    Ok(())
}
fn backend() -> ResultOf<Box<dyn wd_input::GamepadBackend>> {
    #[cfg(windows)]
    {
        if let Some(path) = std::env::var_os("WD_VIGEM_CLIENT") {
            // Host configuration must point to an approved ViGEmClient DLL.
            return Ok(Box::new(
                unsafe { wd_input::DualShock::open(std::path::Path::new(&path)) }.map_err(error)?,
            ));
        }
        Ok(Box::<wd_input::ViGEmBus>::default())
    }
    #[cfg(target_os = "linux")]
    {
        Ok(Box::<wd_input::Uinput>::default())
    }
    #[cfg(target_os = "android")]
    {
        Err("Android operates as client".into())
    }
}
type Workers = LazyLock<Mutex<HashMap<String, Arc<AtomicBool>>>>;
static LISTENERS: Workers = LazyLock::new(Default::default);
enum Request {
    Send(Message),
    Migrate(String),
}
static CLIENTS: LazyLock<Mutex<HashMap<SessionId, mpsc::Sender<Request>>>> =
    LazyLock::new(Default::default);
pub fn stop() {
    if let Ok(mut listeners) = LISTENERS.lock() {
        for (_, flag) in listeners.drain() {
            flag.store(true, Ordering::Release)
        }
    }
    if let Ok(mut clients) = CLIENTS.lock() {
        clients.clear()
    }
    if let Ok(mut service) = HOST.lock() {
        if let Some(mut h) = service.take() {
            h.stop_all()
        }
    }
    emit(json!({"connections":[]}))
}
pub fn close(id: SessionId) -> ResultOf<()> {
    if let Some(tx) = CLIENTS.lock().map_err(error)?.remove(&id) {
        let _ = tx.try_send(Request::Send(Message::Disconnect));
        return Ok(());
    }
    host(|h| {
        h.terminate(id);
        Ok(())
    })?;
    changed();
    Ok(())
}
pub fn send(id: SessionId, message: Message) -> ResultOf<()> {
    enqueue(id, Request::Send(message))
}
pub fn migrate(id: SessionId, local: String) -> ResultOf<()> {
    enqueue(id, Request::Migrate(local))
}
fn enqueue(id: SessionId, r: Request) -> ResultOf<()> {
    CLIENTS
        .lock()
        .map_err(error)?
        .get(&id)
        .ok_or("Disconnected")?
        .try_send(r)
        .map_err(|_| "Queue unavailable".to_string())
}
fn review(peer: DeviceId, key: [u8; 32]) {
    emit(
        json!({"peer":hex::encode(peer.0),"key":hex::encode(key),"fingerprint":hex::encode(wd_crypto::fingerprint(&key).0)}),
    )
}
fn runtime() -> ResultOf<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(error)
}
pub fn listen(
    addr: String,
    transport: String,
    expected: DeviceId,
    profile: VideoProfile,
) -> ResultOf<String> {
    host(|_| Ok(()))?;
    profile.validate().map_err(error)?;
    let addr = addr.parse().map_err(error)?;
    let key = hex::encode(wd_crypto::random::<16>());
    let stop = Arc::new(AtomicBool::new(false));
    LISTENERS
        .lock()
        .map_err(error)?
        .insert(key.clone(), stop.clone());
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let result=runtime().and_then(|rt|rt.block_on(async{
            let(listener,certificate)=Listener::bind(addr,&transport).await.map_err(error)?;
            let info=json!({"listener":key,"certificate":certificate.map(hex::encode)});
            let _=tx.send(Ok(info.to_string()));
            let accepted=tokio::time::timeout(Duration::from_secs(120),listener.accept());
            tokio::pin!(accepted);
            let(socket,remote)=loop{
                tokio::select!{
                    result=&mut accepted=>break result.map_err(error)?.map_err(error)?,
                    _=tokio::time::sleep(Duration::from_millis(100))=>if stop.load(Ordering::Acquire){return Ok(())}
                }
            };
            let connection=socket.connection();
            let mut peer=wd_session::connect(socket,identity()?,expected,false,&Trust(SystemVault),|k|review(expected,k)).await.map_err(error)?;
            let msg=tokio::time::timeout(Duration::from_secs(10),peer.read()).await.map_err(error)?.map_err(error)?;
            if stop.load(Ordering::Acquire){return Ok(())}
            let id=host(|h|{
                let ip=remote.ip();
                match msg{
                    Message::Pin(pin)=>h.accept(&peer.keys,ip,Credential::Pin(&Zeroizing::new(pin))),
                    Message::Invite(code)=>h.accept(&peer.keys,ip,Credential::Invite(code)),
                    Message::Paired=>h.accept(&peer.keys,ip,Credential::Paired),
                    Message::Resume(id)=>h.resume(id,&peer.keys).map(|_|id),
                    _=>return Err("Authentication denied".into())
                }.map_err(error)
            })?;
            changed();
            let mut network=NetworkStats::default();
            let result=serve(id,&mut peer,profile,||connection.as_ref().map(|c|network.sample(c))).await;
            let _=host(|h|{if result.is_err(){h.lost(id,Duration::from_secs(15))}else{h.terminate(id)}Ok(())});
            changed();result
        }));
        if let Err(e) = result {
            let _ = tx.send(Err(e.clone()));
            emit(json!({"listener":key,"error":e}))
        }
        if let Ok(mut l) = LISTENERS.lock() {
            l.remove(&key);
        }
    });
    rx.recv_timeout(Duration::from_secs(10)).map_err(error)?
}
#[cfg(any(windows, target_os = "linux"))]
fn capture(
    target: Target,
    profile: VideoProfile,
) -> ResultOf<wd_session::Pipeline<wd_capture::Desktop>> {
    use wd_capture::Capture;
    use wd_codec::{Backend, Ffmpeg, VideoCodec};
    #[cfg(windows)]
    let mut source = wd_capture::Desktop::default();
    #[cfg(target_os = "linux")]
    let mut source = wd_capture::Desktop::new(profile.clone()).map_err(error)?;
    let target = match target {
        Target::VirtualDisplay(id) => Target::VirtualDisplay(display_source(id)?),
        other => other,
    };
    source.start(target).map_err(error)?;
    let mut codec =
        Ffmpeg::new(Backend::Software, profile.clone(), Chroma::Yuv420).map_err(error)?;
    codec
        .configure(Backend::Nvenc, profile.clone(), true)
        .map_err(error)?;
    Ok(wd_session::Pipeline {
        source,
        codec,
        abr: wd_net::Abr::new(profile).map_err(error)?,
    })
}
async fn serve(
    id: SessionId,
    peer: &mut Peer<Socket>,
    profile: VideoProfile,
    mut network: impl FnMut() -> Option<(u32, u32, u16)>,
) -> ResultOf<()> {
    let target = host(|h| Ok(h.current(id).map_err(error)?.scope.target.clone()))?;
    #[cfg(windows)]
    if let Target::Window(hwnd) | Target::Game(hwnd) = target {
        let sink = wd_input::WindowSink::open(hwnd).map_err(error)?;
        let title = sink.title().map_err(error)?;
        host(|h| {
            h.audit(id, wd_audit::Event::WindowTitle(title))
                .map_err(error)?;
            h.bind(
                id,
                Box::new(wd_input::Routed {
                    sink,
                    guard: Default::default(),
                }),
            )
            .map_err(error)
        })?;
    }
    #[cfg(windows)]
    if let Target::VirtualDisplay(display) = target {
        let enable = host(|h| {
            let s = h.current(id).map_err(error)?;
            Ok(s.tier == Tier::OwnDevice && s.scope.permissions.stylus)
        })?;
        if enable {
            let sink =
                wd_input::TabletSink::new(display, display_source(display)?).map_err(error)?;
            host(|h| {
                h.bind(
                    id,
                    Box::new(wd_input::Routed {
                        sink,
                        guard: Default::default(),
                    }),
                )
                .map_err(error)
            })?;
        }
    }
    peer.send(&Message::Accepted(id, target.clone()))
        .await
        .map_err(error)?;
    #[cfg(any(windows, target_os = "linux"))]
    let mut pipeline: Option<wd_session::Pipeline<wd_capture::Desktop>> = None;
    #[cfg(target_os = "android")]
    let _ = (&profile, &mut network);
    loop {
        let next = {
            let read = tokio::time::timeout(Duration::from_secs(15), peer.read());
            tokio::pin!(read);
            loop {
                tokio::select! {
                    m=&mut read=>break Some(m.map_err(error)?.map_err(error)?),
                    _=tokio::time::sleep(Duration::from_millis(100))=>if host(|h|h.current(id).map(|_|()).map_err(error)).is_err(){break None}
                }
            }
        };
        if next.is_none() || host(|h| h.current(id).map(|_| ()).map_err(error)).is_err() {
            let _ = peer.send(&Message::Disconnect).await;
            return Ok(());
        }
        let result = match next.unwrap() {
            Message::Disconnect => return Ok(()),
            Message::Input(event) => host(|h| h.input(id, event).map_err(error)),
            Message::Overlay(mark) => host(|h| {
                h.observe(id, &mark).map_err(error)?;
                emit(json!({"session":hex::encode(id.0),"overlay":mark}));
                Ok(())
            }),
            Message::File { name, data, drag } => host(|h| {
                let parent = INBOX
                    .lock()
                    .map_err(error)?
                    .clone()
                    .ok_or("No file inbox")?;
                let dir = parent.join(hex::encode(id.0));
                if !h.current(id).map_err(error)?.scope.permissions.files {
                    return Err("Files denied".into());
                }
                for p in [&parent, &dir] {
                    if !p.exists() {
                        std::fs::create_dir(p).map_err(error)?
                    }
                    let meta = p.symlink_metadata().map_err(error)?;
                    if !meta.is_dir() || meta.is_symlink() {
                        return Err("Insecure inbox".into());
                    }
                    #[cfg(windows)]
                    {
                        use std::os::windows::fs::MetadataExt;
                        if meta.file_attributes() & 0x400 != 0 {
                            return Err("Reparse point denied".into());
                        }
                    }
                }
                h.file(id, &dir, &name, &data, drag).map_err(error)
            }),
            Message::Clipboard { image, data } => host(|h| {
                h.clipboard(id, image, Some(data))
                    .map(|_| ())
                    .map_err(error)
            }),
            Message::Ping(n) => peer.send(&Message::Pong(n)).await.map_err(error),
            #[cfg(any(windows, target_os = "linux"))]
            Message::NextFrame | Message::RequestIdr => {
                if pipeline.is_none() {
                    pipeline = Some(capture(target.clone(), profile.clone())?)
                }
                let p = pipeline.as_mut().unwrap();
                let (frame, stats) = p.next_unit(network().unwrap_or_default()).map_err(error)?;
                host(|h| h.current(id).map(|_| ()).map_err(error))?;
                peer.send(&Message::Stats(stats)).await.map_err(error)?;
                peer.video(&frame).await.map_err(error)
            }
            _ => Err("Denied".into()),
        };
        if let Err(e) = result {
            emit(json!({"session":hex::encode(id.0),"denied":e}))
        }
    }
}
pub type Render = fn(SessionId, wd_codec::AccessUnit, &mut Telemetry) -> ResultOf<i64>;
pub static RENDER: OnceLock<Render> = OnceLock::new();
pub fn dial(
    addr: String,
    cert: Option<String>,
    expected: DeviceId,
    login: Message,
) -> ResultOf<String> {
    let addr = addr.parse().map_err(error)?;
    let cert = cert.map(hex::decode).transpose().map_err(error)?;
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let res=runtime().and_then(|rt|rt.block_on(async{
            let socket=tokio::time::timeout(Duration::from_secs(10),Socket::dial(addr,cert)).await.map_err(error)?.map_err(error)?;
            let mut peer=wd_session::connect(socket,identity()?,expected,true,&Trust(SystemVault),|k|review(expected,k)).await.map_err(error)?;
            peer.send(&login).await.map_err(error)?;
            let Message::Accepted(id,target)=tokio::time::timeout(Duration::from_secs(10),peer.read()).await.map_err(error)?.map_err(error)?else{return Err("Access denied".into())};
            let (sender,mut queue)=mpsc::channel(128);
            CLIENTS.lock().map_err(error)?.insert(id,sender);
            let session=hex::encode(id.0);
            let _=tx.send(Ok(session.clone()));
            emit(json!({"session":session,"target":target}));
            let result=async{
                let mut last_rtt=0u32;let mut jitter=0;
                loop{
                    let request=match tokio::time::timeout(Duration::from_secs(3),queue.recv()).await{
                        Ok(Some(r))=>r,Ok(None)=>return Ok(()),Err(_)=>Request::Send(Message::Ping(wd_session::now_ms()))
                    };
                    let msg=match request{Request::Migrate(local)=>{
                        if local.is_empty(){
                            let bind=if addr.is_ipv4(){"0.0.0.0:0"}else{"[::]:0"};
                            if peer.migrate(bind.parse().map_err(error)?).is_err(){continue}
                        }else{peer.migrate(local.parse().map_err(error)?).map_err(error)?;}
                        Message::RequestIdr
                    },Request::Send(msg)=>msg};
                    let start=Instant::now();
                    peer.send(&msg).await.map_err(error)?;
                    match msg{
                        Message::Disconnect=>return Ok(()),
                        Message::NextFrame|Message::RequestIdr=>{
                            let Message::Stats(mut stats)=tokio::time::timeout(Duration::from_secs(10),peer.read()).await.map_err(error)?.map_err(error)?else{return Ok(())};
                            let frame=tokio::time::timeout(Duration::from_secs(10),peer.frame()).await.map_err(error)?.map_err(error)?;
                            if frame.sequence!=stats.frame{return Err("Frame mismatch".into())}
                            if stats.rtt_us==0{stats.rtt_us=last_rtt;stats.jitter_us=jitter}
                            let texture=RENDER.get().ok_or("Native renderer not registered")?(id,frame,&mut stats)?;
                            emit(json!({"session":session,"texture":texture,"telemetry":stats,"ms":stats.milliseconds()}));
                        }
                        Message::Ping(n)=>{
                            let Message::Pong(v)=tokio::time::timeout(Duration::from_secs(8),peer.read()).await.map_err(error)?.map_err(error)?else{return Ok(())};
                            if n!=v{return Err("Heartbeat mismatch".into())}
                            let rtt=wd_session::micros(start.elapsed());jitter=last_rtt.abs_diff(rtt);last_rtt=rtt;
                        }
                        _=>{}
                    }
                }
            }.await;
            CLIENTS.lock().map_err(error)?.remove(&id);
            emit(json!({"disconnected":session}));result
        }));
        if let Err(e) = res {
            let _ = tx.send(Err(e.clone()));
            emit(json!({"error":e}));
        }
    });
    rx.recv_timeout(Duration::from_secs(32)).map_err(error)?
}
#[cfg(any(windows, target_os = "linux"))]
mod seats {
    use super::*;
    use wd_workspace::{DisplayBackend, GuestSandbox, WorkspaceManager, Workspaces};
    static WS: LazyLock<Mutex<Workspaces>> = LazyLock::new(Default::default);
    pub fn display(p: VideoProfile) -> ResultOf<u64> {
        WS.lock()
            .map_err(error)?
            .create_display(
                if cfg!(windows) {
                    DisplayBackend::IddCx
                } else {
                    DisplayBackend::Gamescope
                },
                p,
            )
            .map_err(error)
    }
    pub fn configure_display(id: u64, link: TabletLink, pen: bool) -> ResultOf<()> {
        WS.lock()
            .map_err(error)?
            .tablet(id, link, pen)
            .map_err(error)
    }
    pub fn display_source(id: u64) -> ResultOf<u64> {
        WS.lock().map_err(error)?.source(id).map_err(error)
    }
    pub fn remove_display(id: u64) -> ResultOf<()> {
        WS.lock().map_err(error)?.remove(id).map_err(error)
    }
    pub fn seat(display: u64, uid: u32) -> ResultOf<String> {
        let kind = if cfg!(windows) {
            GuestSandbox::WindowsAppContainer
        } else {
            GuestSandbox::LinuxNamespace {
                uid,
                slice: "worlddesktop.slice".into(),
            }
        };
        let s = WS
            .lock()
            .map_err(error)?
            .create_isolated(display, kind)
            .map_err(error)?;
        Ok(hex::encode(s.id.0))
    }
    pub fn launch(id: WorkspaceId, path: String) -> ResultOf<()> {
        let mut ws = WS.lock().map_err(error)?;
        let app = ws.approve(path.into()).map_err(error)?;
        ws.launch(id, app).map_err(error)
    }
    #[cfg(windows)]
    pub fn transfer(from: u64, to: u64, restore: bool) -> ResultOf<()> {
        static MOVE: LazyLock<Mutex<wd_workspace::WindowTransfer>> =
            LazyLock::new(Default::default);
        let mut win = MOVE.lock().map_err(error)?;
        let hwnd = if restore {
            win.restore()
        } else {
            let display = WS.lock().map_err(error)?.source(to).map_err(error)?;
            win.send(from, display)
        }
        .map_err(error)?;
        emit(json!({"window":hwnd,"restored":restore}));
        Ok(())
    }
    #[cfg(target_os = "linux")]
    pub fn transfer(from: u64, to: u64, restore: bool) -> ResultOf<()> {
        if restore {
            return Err("Isolated compositor".into());
        }
        WS.lock()
            .map_err(error)?
            .move_active_window(from, to)
            .map_err(error)
    }
}
#[cfg(any(windows, target_os = "linux"))]
pub use seats::*;
#[cfg(windows)]
pub fn list_sources() -> ResultOf<String> {
    Ok(json!({"windows":wd_capture::windows::windows().map_err(error)?,"monitors":wd_capture::windows::monitors().map_err(error)?}).to_string())
}
#[cfg(target_os = "linux")]
pub fn list_sources() -> ResultOf<String> {
    let out = std::process::Command::new("pw-dump")
        .output()
        .map_err(error)?;
    if !out.status.success() {
        return Err("PipeWire unavailable".into());
    }
    let nodes: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).map_err(error)?;
    let sources: Vec<_> = nodes
        .into_iter()
        .filter(|v| v["info"]["props"]["media.class"] == "Video/Source")
        .map(|v| json!([v["id"], v["info"]["props"]["node.name"]]))
        .collect();
    Ok(json!({"monitors":sources}).to_string())
}
// The generated ABI is shared by all clients. Host operations require a desktop OS.
#[cfg(target_os = "android")]
macro_rules! desktop_only {
    ($($name:ident($($arg:ident:$ty:ty),*) -> $result:ty;)+)=>{
        $(pub fn $name($($arg:$ty),*)->ResultOf<$result>{
            Err("This operation requires a desktop host".into())
        })+
    }
}
#[cfg(target_os = "android")]
desktop_only! {
    display(_profile:VideoProfile)->u64;
    remove_display(_id:u64)->();
    seat(_display:u64,_uid:u32)->String;
    launch(_seat:WorkspaceId,_app:String)->();
    transfer(_from:u64,_to:u64,_restore:bool)->();
    configure_display(_id:u64,_link:TabletLink,_pen:bool)->();
    list_sources()->String;
}
#[cfg(target_os = "android")]
pub fn migrate_clients() {
    if let Ok(clients) = CLIENTS.lock() {
        for tx in clients.values() {
            let _ = tx.try_send(Request::Migrate(String::new()));
        }
    }
}
