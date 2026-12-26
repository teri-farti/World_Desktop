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
    Transfer(Message, tokio::sync::SemaphorePermit<'static>),
    Migrate(String),
}
struct Client {
    remote: DeviceId,
    _cancel: tokio::sync::oneshot::Sender<()>,
    tx: mpsc::Sender<Request>,
    frames: Arc<Mutex<Option<PendingFrame>>>,
}
struct PendingFrame {
    stats: Telemetry,
    bgra: Option<Vec<u8>>,
    ready: Instant,
}
type FrameSlot = Arc<Mutex<Option<PendingFrame>>>;
static CLIENTS: LazyLock<Mutex<HashMap<SessionId, Client>>> = LazyLock::new(Default::default);
pub fn revoke_device(remote: DeviceId) -> ResultOf<()> {
    CLIENTS
        .lock()
        .map_err(error)?
        .retain(|_, client| client.remote != remote);
    if let Some(h) = HOST.lock().map_err(error)?.as_mut() {
        h.remove(remote)
    }
    changed();
    Ok(())
}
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
    if CLIENTS.lock().map_err(error)?.remove(&id).is_some() {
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
    static BYTES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(128 * 1024 * 1024);
    match &message {
        Message::Clipboard { data, .. } | Message::File { data, .. } => {
            let capacity = BYTES
                .try_acquire_many(data.len().try_into().map_err(error)?)
                .map_err(error)?;
            enqueue(id, Request::Transfer(message, capacity))
        }
        _ => enqueue(id, Request::Send(message)),
    }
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
        .tx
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
pub struct StreamConfig {
    pub profile: VideoProfile,
    pub backend: wd_codec::Backend,
    pub chroma: Chroma,
    pub fallback: bool,
}
impl StreamConfig {
    pub fn from_json(json: &str) -> ResultOf<Self> {
        use wd_codec::Backend::*;
        let value: serde_json::Value = serde_json::from_str(json).map_err(error)?;
        let backend = match value
            .get("backend")
            .and_then(|b| b.as_str())
            .unwrap_or("nvenc")
        {
            "nvenc" => Nvenc,
            "amf" => Amf,
            "qsv" => Qsv,
            "vaapi" => VaApi,
            "software" => Software,
            _ => return Err("Unsupported encoder".into()),
        };
        let chroma = match value
            .get("chroma")
            .and_then(|b| b.as_str())
            .unwrap_or("420")
        {
            "420" => Chroma::Yuv420,
            "444" => Chroma::Yuv444,
            _ => return Err("Unsupported chroma".into()),
        };
        let fallback = value
            .get("software_fallback")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let profile: VideoProfile = serde_json::from_value(value).map_err(error)?;
        profile.validate().map_err(error)?;
        Ok(Self {
            profile,
            backend,
            chroma,
            fallback,
        })
    }
}
pub fn listen(
    addr: String,
    transport: String,
    expected: DeviceId,
    config: StreamConfig,
) -> ResultOf<String> {
    host(|_| Ok(()))?;
    let addr: std::net::SocketAddr = addr.parse().map_err(error)?;
    let key = hex::encode(wd_crypto::random::<16>());
    let stop = Arc::new(AtomicBool::new(false));
    LISTENERS
        .lock()
        .map_err(error)?
        .insert(key.clone(), stop.clone());
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let run = async {
            let (listener, certificate) = Listener::bind(addr, &transport).await.map_err(error)?;
            let info = json!({"listener":key,"address":listener.local_addr().map_err(error)?.to_string(),"certificate":certificate.map(hex::encode)});
            if tx.send(Ok(info.to_string())).is_err() {
                return Ok(());
            }
            let accepted = tokio::time::timeout(Duration::from_secs(120), listener.accept());
            tokio::pin!(accepted);
            let (socket, remote) = loop {
                tokio::select! {
                    result=&mut accepted=>break result.map_err(error)?.map_err(error)?,
                    _=tokio::time::sleep(Duration::from_millis(100))=>if stop.load(Ordering::Acquire){return Ok(())}
                }
            };
            let connection = socket.connection();
            let mut peer = wd_session::connect(
                socket,
                identity()?,
                expected,
                false,
                &Trust(SystemVault),
                |k| review(expected, k),
            )
            .await
            .map_err(error)?;
            let msg = tokio::time::timeout(Duration::from_secs(10), peer.read())
                .await
                .map_err(error)?
                .map_err(error)?;
            if stop.load(Ordering::Acquire) {
                return Ok(());
            }
            let id = host(|h| {
                let trust = Trust(SystemVault);
                if stop.load(Ordering::Acquire)
                    || trust.pinned(expected).map_err(error)? != Some(peer.keys.fingerprint())
                {
                    return Err("Pin changed".into());
                }
                let ip = remote.ip();
                match msg {
                    Message::Pin(pin) => {
                        h.accept(&peer.keys, ip, Credential::Pin(&Zeroizing::new(pin)))
                    }
                    Message::Invite(code) => h.accept(&peer.keys, ip, Credential::Invite(code)),
                    Message::Paired => h.accept(&peer.keys, ip, Credential::Paired),
                    Message::Resume(id) => h.resume(id, &peer.keys).map(|_| id),
                    _ => return Err("Authentication denied".into()),
                }
                .map_err(error)
            })?;
            changed();
            let mut network = NetworkStats::default();
            let result = serve(id, &mut peer, config, || {
                connection.as_ref().map(|c| network.sample(c))
            })
            .await;
            let _ = host(|h| {
                if result.is_err() {
                    h.lost(id, Duration::from_secs(15))
                } else {
                    h.terminate(id)
                }
                Ok(())
            });
            changed();
            result
        };
        let result = runtime().and_then(|rt| rt.block_on(run));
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
    config: &StreamConfig,
    #[cfg(windows)] guest: Option<wd_workspace::GuestWindow>,
) -> ResultOf<wd_session::Pipeline<wd_capture::Desktop>> {
    let profile = config.profile.clone();
    use wd_capture::Capture;
    use wd_codec::{Backend, Ffmpeg, VideoCodec};
    #[cfg(windows)]
    let mut source = wd_capture::Desktop::default();
    #[cfg(target_os = "linux")]
    let mut source = wd_capture::Desktop::new(profile.clone()).map_err(error)?;
    #[cfg(windows)]
    let target = match target {
        Target::VirtualDisplay(id) => Target::VirtualDisplay(display_source(id)?),
        other => other,
    };
    #[cfg(target_os = "linux")]
    if let Target::Workspace(id) = target {
        source.attach(
            seats::WS
                .lock()
                .map_err(error)?
                .channel(id)
                .map_err(error)?
                .0,
        );
    } else if let Target::VirtualDisplay(id) = target {
        let output = seats::WS
            .lock()
            .map_err(error)?
            .monitor(id)
            .map_err(error)?;
        source.attach_output(move || output.frame());
    } else {
        source.start(target).map_err(error)?;
    }
    #[cfg(windows)]
    if let Some(window) = guest {
        source.attach(window.renderer().map_err(error)?)
    } else {
        source.start(target).map_err(error)?;
    }
    let mut codec =
        Ffmpeg::new(Backend::Software, profile.clone(), config.chroma).map_err(error)?;
    codec
        .configure(config.backend, profile.clone(), config.fallback)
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
    config: StreamConfig,
    mut network: impl FnMut() -> Option<(u32, u32, u16)>,
) -> ResultOf<()> {
    let target = host(|h| Ok(h.current(id).map_err(error)?.scope.target.clone()))?;
    #[cfg(windows)]
    let mut observed = None;
    #[cfg(windows)]
    if let Target::Window(hwnd) | Target::Game(hwnd) = target {
        let sink = wd_input::WindowSink::open(hwnd).map_err(error)?;
        let title = sink.title().map_err(error)?;
        observed = Some((
            wd_input::WindowSink::open(hwnd).map_err(error)?,
            title.clone(),
        ));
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
    #[cfg(any(windows, target_os = "linux"))]
    if let Target::VirtualDisplay(display) = target {
        let enable = host(|h| {
            let s = h.current(id).map_err(error)?;
            Ok(s.tier == Tier::OwnDevice && s.scope.permissions.stylus)
        })?;
        if enable && seats::WS.lock().map_err(error)?.pen_enabled(display) {
            #[cfg(target_os = "linux")]
            let sink = seats::WS
                .lock()
                .map_err(error)?
                .monitor(display)
                .map_err(error)?
                .pen(display)
                .map_err(error)?;
            #[cfg(windows)]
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
    #[cfg(target_os = "linux")]
    if let Target::Workspace(seat) = target {
        let (_, sink) = seats::WS
            .lock()
            .map_err(error)?
            .channel(seat)
            .map_err(error)?;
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
    #[cfg(windows)]
    let mut guest = if let Target::Workspace(seat) = target {
        let window = seats::WS
            .lock()
            .map_err(error)?
            .window(seat)
            .map_err(error)?;
        let sink = window.sink().map_err(error)?;
        let title = window.title().map_err(error)?;
        host(|h| {
            h.audit(id, wd_audit::Event::WindowTitle(title.clone()))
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
        Some((window, title))
    } else {
        None
    };
    peer.send(&Message::Accepted(id, target.clone()))
        .await
        .map_err(error)?;
    #[cfg(any(windows, target_os = "linux"))]
    let mut pipeline: Option<wd_session::Pipeline<wd_capture::Desktop>> = None;
    #[cfg(any(windows, target_os = "linux"))]
    let mut next_frame = Instant::now();
    #[cfg(target_os = "android")]
    let _ = (
        &config.profile,
        config.backend,
        config.chroma,
        config.fallback,
        &mut network,
    );
    loop {
        let next = {
            let read = tokio::time::timeout(
                Duration::from_secs(15),
                peer.read_for_host(|u| host(|h| h.permit_upload(id, u).map_err(error)).is_ok()),
            );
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
                #[cfg(windows)]
                if let Some((window, previous)) = observed.as_mut() {
                    let title = window.title().map_err(error)?;
                    if title != *previous {
                        host(|h| {
                            h.audit(id, wd_audit::Event::WindowTitle(title.clone()))
                                .map_err(error)
                        })?;
                        *previous = title;
                    }
                }
                #[cfg(windows)]
                if let Some((window, previous)) = guest.as_mut() {
                    let title = window.title().map_err(error)?;
                    if title != *previous {
                        host(|h| {
                            h.audit(id, wd_audit::Event::WindowTitle(title.clone()))
                                .map_err(error)
                        })?;
                        *previous = title;
                    }
                }
                if pipeline.is_none() {
                    pipeline = Some(capture(
                        target.clone(),
                        &config,
                        #[cfg(windows)]
                        guest.as_ref().map(|(w, _)| w.clone()),
                    )?)
                }
                let p = pipeline.as_mut().unwrap();
                tokio::time::sleep_until(next_frame.into()).await;
                host(|h| h.current(id).map(|_| ()).map_err(error))?;
                next_frame =
                    Instant::now() + Duration::from_secs_f64(1.0 / p.abr.profile().fps as f64);
                let profile = p.abr.profile();
                let (frame, stats) = p.next_unit(network().unwrap_or_default()).map_err(error)?;
                host(|h| h.current(id).map(|_| ()).map_err(error))?;
                peer.send(&Message::Stats(stats, profile, config.chroma))
                    .await
                    .map_err(error)?;
                tokio::time::timeout(Duration::from_secs(5), peer.video(&frame))
                    .await
                    .map_err(error)?
                    .map_err(error)?;
                Ok(())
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
        let run = async {
            let socket = tokio::time::timeout(Duration::from_secs(10), Socket::dial(addr, cert))
                .await
                .map_err(error)?
                .map_err(error)?;
            let mut peer = wd_session::connect(
                socket,
                identity()?,
                expected,
                true,
                &Trust(SystemVault),
                |k| review(expected, k),
            )
            .await
            .map_err(error)?;
            if TRUST
                .lock()
                .map_err(error)?
                .pinned(expected)
                .map_err(error)?
                != Some(peer.keys.fingerprint())
            {
                return Err("Pin changed".into());
            }
            let mut login = login;
            let sent = peer.send(&login).await;
            if let Message::Pin(secret) = &mut login {
                use zeroize::Zeroize;
                secret.zeroize()
            }
            sent.map_err(error)?;
            let Message::Accepted(id, target) =
                tokio::time::timeout(Duration::from_secs(10), peer.read())
                    .await
                    .map_err(error)?
                    .map_err(error)?
            else {
                return Err("Access denied".into());
            };
            let (sender, mut queue) = mpsc::channel(128);
            let frames = FrameSlot::default();
            let (cancel, stop) = tokio::sync::oneshot::channel();
            {
                let trust = TRUST.lock().map_err(error)?;
                if trust.pinned(expected).map_err(error)? != Some(peer.keys.fingerprint()) {
                    return Err("Pin changed".into());
                }
                let mut clients = CLIENTS.lock().map_err(error)?;
                if clients.contains_key(&id) {
                    return Err("Session ID in use".into());
                }
                clients.insert(
                    id,
                    Client {
                        remote: expected,
                        _cancel: cancel,
                        tx: sender,
                        frames: frames.clone(),
                    },
                );
            }
            let session = hex::encode(id.0);
            if tx.send(Ok(session.clone())).is_err() {
                remove_client(id, &frames)?;
                return Err("Connection cancelled".into());
            }
            emit(json!({"session":session,"target":target}));
            let result = tokio::select! {
                biased;
                _=stop=>{
                    let _=tokio::time::timeout(Duration::from_millis(250),peer.send(&Message::Disconnect)).await;
                    Ok(())
                }
                result=client_loop(&mut peer,&mut queue,id,addr,&frames)=>result
            };

            remove_client(id, &frames)?;
            emit(json!({"disconnected":session}));
            result
        };
        let res = runtime().and_then(|rt| rt.block_on(run));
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
    pub(super) static WS: LazyLock<Mutex<Workspaces>> = LazyLock::new(Default::default);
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
    #[cfg(windows)]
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
        let name = std::path::Path::new(&path)
            .file_name()
            .ok_or("Missing executable name")?
            .to_string_lossy()
            .into_owned();
        {
            let mut ws = WS.lock().map_err(error)?;
            let app = ws.approve(path.into()).map_err(error)?;
            ws.launch(id, app).map_err(error)?;
        }
        if let Some(h) = HOST.lock().map_err(error)?.as_mut() {
            for link in h.indicators() {
                if link.session.scope.target == Target::Workspace(id)
                    && h.current(link.session.id).is_ok()
                {
                    h.audit(link.session.id, wd_audit::Event::Launched(name.clone()))
                        .map_err(error)?;
                }
            }
        }
        Ok(())
    }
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
}
#[cfg(any(windows, target_os = "linux"))]
pub use seats::*;
#[cfg(windows)]
pub fn list_sources() -> ResultOf<String> {
    Ok(json!({"windows":wd_capture::windows::windows().map_err(error)?,"monitors":wd_capture::windows::monitors().map_err(error)?}).to_string())
}
#[cfg(target_os = "linux")]
pub fn list_sources() -> ResultOf<String> {
    let outputs = wd_workspace::outputs().unwrap_or_default();
    let nodes = std::process::Command::new("pw-dump")
        .output()
        .ok()
        .filter(|v| v.status.success())
        .and_then(|v| serde_json::from_slice::<Vec<serde_json::Value>>(&v.stdout).ok());
    if outputs.is_empty() && nodes.is_none() {
        return Err("Neither PipeWire nor Sway is available".into());
    }
    let sources: Vec<_> = nodes
        .unwrap_or_default()
        .into_iter()
        .filter(|v| v["info"]["props"]["media.class"] == "Video/Source")
        .map(|v| json!([v["id"], v["info"]["props"]["node.name"]]))
        .collect();
    Ok(json!({"monitors":sources,"outputs":outputs}).to_string())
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
        for client in clients.values() {
            let _ = client.tx.try_send(Request::Migrate(String::new()));
        }
    }
}

fn remove_client(id: SessionId, slot: &FrameSlot) -> ResultOf<()> {
    let mut clients = CLIENTS.lock().map_err(error)?;
    if clients
        .get(&id)
        .is_some_and(|c| Arc::ptr_eq(&c.frames, slot))
    {
        clients.remove(&id);
    }
    Ok(())
}
pub fn frame_bytes(id: SessionId, n: u64) -> ResultOf<Vec<u8>> {
    let slot = CLIENTS
        .lock()
        .map_err(error)?
        .get(&id)
        .ok_or("Disconnected")?
        .frames
        .clone();
    let mut current = slot.lock().map_err(error)?;
    current
        .as_mut()
        .filter(|f| f.stats.frame == n)
        .and_then(|f| f.bgra.take())
        .ok_or_else(|| "Frame unavailable".into())
}
pub fn presented(id: SessionId, n: u64) -> ResultOf<()> {
    let slot = CLIENTS
        .lock()
        .map_err(error)?
        .get(&id)
        .ok_or("Disconnected")?
        .frames
        .clone();
    let mut state = slot.lock().map_err(error)?;
    let f = state
        .take_if(|f| f.stats.frame == n && f.bgra.is_none())
        .ok_or("Frame unavailable")?;
    let mut stats = f.stats;
    stats.render_us = wd_session::micros(f.ready.elapsed());
    emit_presented(id, &stats);
    Ok(())
}
pub fn emit_presented(id: SessionId, stats: &Telemetry) {
    emit(
        json!({"session":hex::encode(id.0),"presented":stats.frame,"telemetry":stats,"ms":stats.milliseconds(),"latency":latency(stats)}),
    )
}
fn latency(stats: &Telemetry) -> serde_json::Value {
    let [capture, encode, rtt, jitter, decode, render] = stats.milliseconds();
    json!({"capture_ms":capture,"encode_ms":encode,"network_rtt_ms":rtt,"network_jitter_ms":jitter,"decode_ms":decode,"render_ms":render})
}
struct Display<'a> {
    slot: &'a FrameSlot,
    #[cfg(not(target_os = "android"))]
    decoder: Option<wd_codec::Ffmpeg>,
}
impl Display<'_> {
    fn output_frame(
        &mut self,
        chroma: Chroma,
        id: SessionId,
        frame: wd_codec::AccessUnit,
        profile: &VideoProfile,
        stats: &mut Telemetry,
    ) -> ResultOf<Option<i64>> {
        profile.validate().map_err(error)?;
        if let Some(render) = RENDER.get() {
            return Ok(Some(render(id, frame, stats)?));
        }
        #[cfg(target_os = "android")]
        {
            let _ = (self.slot, chroma);
            Err("Register a Surface before requesting video".into())
        }
        #[cfg(not(target_os = "android"))]
        {
            use wd_codec::VideoCodec;
            if self.decoder.as_ref().is_none_or(|d| d.chroma != chroma) {
                self.decoder = Some(
                    wd_codec::Ffmpeg::new(wd_codec::Backend::Software, profile.clone(), chroma)
                        .map_err(error)?,
                )
            }
            let codec = self.decoder.as_mut().ok_or("Decoder unavailable")?;
            codec.reconfigure(profile.clone()).map_err(error)?;
            let start = Instant::now();
            let pixels = codec.decode(frame).map_err(error)?;
            stats.decode_us = wd_session::micros(start.elapsed());
            stats.render_us = 0;
            *self.slot.lock().map_err(error)? = Some(PendingFrame {
                stats: stats.clone(),
                bgra: Some(pixels.bgra),
                ready: Instant::now(),
            });
            Ok(None)
        }
    }
}
async fn client_loop(
    peer: &mut Peer<Socket>,
    queue: &mut mpsc::Receiver<Request>,
    id: SessionId,
    addr: std::net::SocketAddr,
    slot: &FrameSlot,
) -> ResultOf<()> {
    let session = hex::encode(id.0);
    let mut display = Display {
        slot,
        #[cfg(not(target_os = "android"))]
        decoder: None,
    };
    let mut last_rtt = 0u32;
    let mut jitter = 0;
    let mut last_ping = None::<Instant>;
    loop {
        let request = if last_ping.is_none_or(|t| t.elapsed() >= Duration::from_secs(2)) {
            Request::Send(Message::Ping(wd_session::now_ms()))
        } else {
            match tokio::time::timeout(Duration::from_secs(3), queue.recv()).await {
                Ok(Some(r)) => r,
                Ok(None) => return Ok(()),
                Err(_) => Request::Send(Message::Ping(wd_session::now_ms())),
            }
        };
        let msg = match request {
            Request::Migrate(local) => {
                if local.is_empty() {
                    let bind = if addr.is_ipv4() {
                        "0.0.0.0:0"
                    } else {
                        "[::]:0"
                    };
                    if peer.migrate(bind.parse().map_err(error)?).is_err() {
                        continue;
                    }
                } else {
                    peer.migrate(local.parse().map_err(error)?).map_err(error)?;
                }
                Message::RequestIdr
            }
            Request::Send(msg) => msg,
            Request::Transfer(msg, capacity) => {
                tokio::time::timeout(Duration::from_secs(60), peer.send(&msg))
                    .await
                    .map_err(error)?
                    .map_err(error)?;
                drop(capacity);
                continue;
            }
        };
        let start = Instant::now();
        peer.send(&msg).await.map_err(error)?;
        match msg {
            Message::Disconnect => return Ok(()),
            Message::NextFrame | Message::RequestIdr => {
                let Message::Stats(mut stats, profile, chroma) =
                    tokio::time::timeout(Duration::from_secs(10), peer.read())
                        .await
                        .map_err(error)?
                        .map_err(error)?
                else {
                    return Ok(());
                };
                let frame = tokio::time::timeout(Duration::from_secs(10), peer.frame())
                    .await
                    .map_err(error)?
                    .map_err(error)?;
                if frame.sequence != stats.frame {
                    return Err("Frame mismatch".into());
                }
                if stats.rtt_us == 0 {
                    stats.rtt_us = last_rtt;
                    stats.jitter_us = jitter
                }
                let texture = display.output_frame(chroma, id, frame, &profile, &mut stats)?;
                emit(
                    json!({"session":session,"texture":texture,"profile":profile,"chroma":chroma,"telemetry":stats,"ms":stats.milliseconds(),"latency":latency(&stats)}),
                );
            }
            Message::Ping(n) => {
                let Message::Pong(v) = tokio::time::timeout(Duration::from_secs(8), peer.read())
                    .await
                    .map_err(error)?
                    .map_err(error)?
                else {
                    return Ok(());
                };
                if n != v {
                    return Err("Heartbeat mismatch".into());
                }
                let rtt = wd_session::micros(start.elapsed());
                jitter = if last_rtt == 0 {
                    0
                } else {
                    last_rtt.abs_diff(rtt)
                };
                last_rtt = rtt;
                last_ping = Some(Instant::now());
            }
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fallback_frame_is_single_use_and_bound_to_session_and_sequence() {
        let id = SessionId([71; 16]);
        let stats = Telemetry {
            frame: 42,
            capture_us: 1500,
            encode_us: 3000,
            rtt_us: 10500,
            jitter_us: 200,
            decode_us: 30,
            render_us: 0,
            bitrate_kbps: 3000,
            reason: AbrReason::Stable,
        };
        assert_eq!(latency(&stats)["network_rtt_ms"], 10.5);
        let (tx, _) = mpsc::channel(1);
        let frames = Arc::new(Mutex::new(Some(PendingFrame {
            stats,
            bgra: Some(vec![0, 10, 20, 255]),
            ready: Instant::now(),
        })));
        CLIENTS.lock().unwrap().insert(
            id,
            Client {
                remote: DeviceId([5; 32]),
                _cancel: tokio::sync::oneshot::channel().0,
                tx,
                frames: frames.clone(),
            },
        );
        assert!(frame_bytes(SessionId([0; 16]), 42).is_err());
        assert!(frame_bytes(id, 41).is_err());
        assert!(presented(id, 42).is_err());
        assert_eq!(frame_bytes(id, 42).unwrap(), [0, 10, 20, 255]);
        assert!(frame_bytes(id, 42).is_err());
        presented(id, 42).unwrap();
        assert!(presented(id, 42).is_err());
        remove_client(id, &frames).unwrap();
    }
}
