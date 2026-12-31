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
#[path = "sound.rs"]
pub mod sound;
#[cfg(any(windows, target_os = "linux"))]
#[path = "video.rs"]
mod video;
pub type ResultOf<T> = Result<T, String>;
pub fn error(e: impl std::fmt::Debug) -> String {
    let message = format!("{e:?}");
    if message == "Kind(PermissionDenied)" {
        return "Нет доступа к выбранной цели. Проверьте, что экран или окно ещё открыто и разрешено для этого места.".into();
    }
    message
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
                let before = h.session_count();
                h.watchdog(Instant::now(), wd_session::now_ms());
                Ok(before != h.session_count())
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
            return Ok(Box::new(unsafe {
                wd_input::ConfiguredDualShock::new(path.into())
            }));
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
// A new subscription belongs to the current run. A stop cannot be missed
// between constructing a connection future and polling it for the first time.
static STOP: LazyLock<tokio::sync::watch::Sender<()>> =
    LazyLock::new(|| tokio::sync::watch::channel(()).0);

async fn until_stopped<T>(
    mut stop: tokio::sync::watch::Receiver<()>,
    work: impl std::future::Future<Output = ResultOf<T>>,
) -> ResultOf<T> {
    tokio::select! {
        biased;
        _ = stop.changed() => Err("Connection cancelled".into()),
        result = work => result,
    }
}
enum Request {
    Send(Message),
    Transfer(Message, tokio::sync::SemaphorePermit<'static>),
    Migrate(String),
}
struct Client {
    remote: DeviceId,
    audio: sound::Controls,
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
static SAVED: LazyLock<Mutex<HashMap<DeviceId, tokio::sync::watch::Sender<()>>>> =
    LazyLock::new(Default::default);
pub fn cancel_saved(id: DeviceId) -> ResultOf<()> {
    SAVED.lock().map_err(error)?.remove(&id);
    Ok(())
}
pub fn revoke_device(remote: DeviceId) -> ResultOf<()> {
    cancel_saved(remote)?;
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
    // Serialize the cancellation boundary with creating a host listener.
    // Even a poisoned manager must be taken out of service on shutdown.
    let mut service = HOST.lock().unwrap_or_else(|e| e.into_inner());
    STOP.send_replace(());
    if let Ok(mut active) = SAVED.lock() {
        active.clear();
    }
    if let Ok(mut clients) = CLIENTS.lock() {
        clients.clear()
    }
    if let Some(mut h) = service.take() {
        h.stop_all()
    }
    drop(service);
    if let Ok(mut marks) = MARKS.lock() {
        marks.clear();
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
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(error)
}
type OverlayQueue = std::collections::VecDeque<(Instant, Spectator)>;
static MARKS: LazyLock<Mutex<HashMap<SessionId, OverlayQueue>>> = LazyLock::new(Default::default);
#[cfg(not(target_os = "android"))]
fn take_marks(id: SessionId) -> ResultOf<Vec<Spectator>> {
    Ok(MARKS
        .lock()
        .map_err(error)?
        .remove(&id)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(t, mut mark)| {
            let age = t.elapsed().as_millis();
            match &mut mark {
                Spectator::Pointer { .. } if age < 400 => Some(mark),
                Spectator::Mark { ttl_ms, .. } if age < *ttl_ms as u128 => {
                    *ttl_ms -= age as u32;
                    Some(mark)
                }
                _ => None,
            }
        })
        .collect())
}
#[derive(Clone)]
pub struct StreamConfig {
    // Set only by listen_station, never parsed from saved video preferences.
    pub station: Option<Scope>,
    pub grace: Duration,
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
        let profile: VideoProfile = serde_json::from_value(value.clone()).map_err(error)?;
        profile.validate().map_err(error)?;
        Ok(Self {
            station: None,
            profile,
            grace: Duration::from_secs(value["grace"].as_u64().unwrap_or(15).min(300)),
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
    access: Option<wd_crypto::SavedAccess>,
) -> ResultOf<String> {
    let stop = host(|_| Ok(STOP.subscribe()))?;
    let cancel = if access.is_some() {
        let (sender, receiver) = tokio::sync::watch::channel(());
        let mut active = SAVED.lock().map_err(error)?;
        if active.get(&expected).is_some_and(|tx| !tx.is_closed()) {
            return Err("Listener already running".into());
        }
        active.insert(expected, sender);
        Some(receiver)
    } else {
        None
    };
    let addr: std::net::SocketAddr = addr.parse().map_err(error)?;
    let key = hex::encode(wd_crypto::random::<16>());
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let run = async {
            let (listener, certificate) = Listener::bind(addr, &transport).await.map_err(error)?;
            let info = json!({"listener":key,"address":listener.local_addr().map_err(error)?.to_string(),"certificate":certificate.map(hex::encode)});
            if tx.send(Ok(info.to_string())).is_err() {
                return Ok(());
            }
            let session = Incoming {
                listener: &listener,
                key: &key,
                expected,
                config,
                stop: &stop,
                access: access.as_ref(),
                cancel: cancel.as_ref(),
            };
            if let Some(mut cancelled) = cancel.clone() {
                loop {
                    tokio::select! {
                        biased;
                        _ = cancelled.changed() => return Ok(()),
                        result = session.receive() => {
                            if let Err(e) = result { emit(json!({"listener":key,"error":e})) }
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(150)).await;
                }
            }
            session.receive().await
        };
        let result = runtime().and_then(|rt| rt.block_on(until_stopped(stop.clone(), run)));
        if let Err(e) = result {
            let _ = tx.send(Err(e.clone()));
            if !stop.has_changed().unwrap_or(true) {
                emit(json!({"listener":key,"error":e}))
            }
        }
        emit(json!({"listener_done":key}));
    });
    rx.recv_timeout(Duration::from_secs(10)).map_err(error)?
}
pub fn monitors() -> ResultOf<Vec<(u64, String)>> {
    let mut sources: serde_json::Value = serde_json::from_str(&list_sources()?).map_err(error)?;
    serde_json::from_value(sources["monitors"].take()).map_err(error)
}

pub fn unique_monitor(sources: &[(u64, String)], name: &str) -> ResultOf<u64> {
    let mut matches = sources
        .iter()
        .filter(|(_, n)| n == name && !name.trim().is_empty());
    let id = matches.next().ok_or("Saved screen unavailable")?.0;
    if matches.next().is_some() {
        return Err("Ambiguous screen name".into());
    }
    Ok(id)
}

#[test]
fn resolve_only_an_unambiguous_monitor() {
    let screens = [
        (7, "screen".into()),
        (9, "other".into()),
        (13, "other".into()),
        (15, "".into()),
    ];
    assert_eq!(unique_monitor(&screens, "screen"), Ok(7));
    for name in ["missing", "other", ""] {
        assert!(unique_monitor(&screens, name).is_err());
    }
}

struct Incoming<'a> {
    listener: &'a Listener,
    key: &'a str,
    expected: DeviceId,
    config: StreamConfig,
    stop: &'a tokio::sync::watch::Receiver<()>,
    access: Option<&'a wd_crypto::SavedAccess>,
    cancel: Option<&'a tokio::sync::watch::Receiver<()>>,
}
impl Incoming<'_> {
    async fn receive(&self) -> ResultOf<()> {
        let expected = self.expected;
        let key = self.key;
        let config = self.config.clone();
        let (socket, remote) = if self.access.is_some() {
            self.listener.accept().await.map_err(error)?
        } else {
            tokio::time::timeout(Duration::from_secs(120), self.listener.accept())
                .await
                .map_err(error)?
                .map_err(error)?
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
        let grant = if let Some(saved) = self.access {
            if !matches!(msg, Message::Paired) || saved.fingerprint != peer.keys.fingerprint() {
                return Err("Paired device required".into());
            }
            let monitor = unique_monitor(&monitors()?, &saved.monitor)?;
            Some(Scope {
                target: Target::Physical(monitor),
                permissions: saved.permissions.clone(),
            })
        } else {
            None
        };
        let id = host(|h| {
            let trust = Trust(SystemVault);
            if self.stop.has_changed().unwrap_or(true)
                || self
                    .cancel
                    .is_some_and(|rx| rx.has_changed().unwrap_or(true))
                || trust.pinned(expected).map_err(error)? != Some(peer.keys.fingerprint())
            {
                return Err("Pin changed".into());
            }
            if let Some(scope) = config.station.clone() {
                if self.access.is_some()
                    || !matches!(msg, Message::Paired)
                    || !trust.contact(expected).map_err(error)?.is_some_and(|c| {
                        c.tier == Tier::OwnDevice && c.fingerprint == peer.keys.fingerprint()
                    })
                {
                    return Err("Paired owner required".into());
                }
                return h.accept_station(&peer.keys, scope).map_err(error);
            }
            if let Some(scope) = grant {
                h.allow(expected, peer.keys.fingerprint(), Tier::OwnDevice, scope);
            }
            let ip = remote.ip();
            let id = match msg {
                Message::Pin(pin) => {
                    h.accept(&peer.keys, ip, Credential::Pin(&Zeroizing::new(pin)))
                }
                Message::Invite(code) => h.accept(&peer.keys, ip, Credential::Invite(code)),
                Message::Paired => h.accept(&peer.keys, ip, Credential::Paired),
                Message::Resume(id) => h.resume(id, &peer.keys).map(|_| id),
                _ => return Err("Authentication denied".into()),
            }
            .map_err(error)?;
            // Only the saved, local grant can opt in. Never infer consent from
            // a paired login on a one-shot listener or a resume request.
            if self.access.is_some_and(|a| a.auto_control) {
                if let Err(e) = h.control(id, true) {
                    h.terminate(id);
                    return Err(error(e));
                }
            }
            Ok(id)
        })?;
        if self.access.is_none() {
            emit(json!({"accepted":key}));
        }
        changed();
        let mut network = NetworkStats::default();
        let grace = config.grace;
        let result = async {
            let mut lifetime = host(|h| h.lifetime(id).map_err(error))?;
            let (mut peer, link) = peer.with_audio().map_err(error)?;
            tokio::select! {
                biased;
                _ = lifetime.changed() => Ok(()),
                result = serve(id, &mut peer, link, config, self.access.and_then(|a| a.wake_target), || {
                    connection.as_ref().map(|c| network.sample(c))
                }) => result,
            }
        }
        .await;
        let _ = host(|h| {
            if result.is_err() && !grace.is_zero() {
                h.lost(id, grace)
            } else {
                h.terminate(id)
            }
            Ok(())
        });
        if let Ok(mut marks) = MARKS.lock() {
            marks.remove(&id);
        }
        changed();
        result
    }
}
#[cfg(any(windows, target_os = "linux"))]
fn capture(
    target: Target,
    config: &StreamConfig,
    #[cfg(windows)] guest: Option<wd_workspace::GuestWindow>,
) -> ResultOf<wd_session::Pipeline<wd_capture::Desktop>> {
    let profile = config.profile.clone();
    use wd_capture::Capture;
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
    let codec = wd_codec::Ffmpeg::stream(
        config.backend,
        profile.clone(),
        config.chroma,
        config.fallback,
    )
    .map_err(error)?;
    Ok(wd_session::Pipeline {
        source,
        codec,
        abr: wd_net::Abr::new(profile).map_err(error)?,
    })
}

async fn serve(
    id: SessionId,
    peer: &mut Peer<wd_net::Mux>,
    audio: wd_session::AudioLink,
    config: StreamConfig,
    wake_target: Option<[u8; 6]>,
    mut network: impl FnMut() -> Option<(u32, u32, u16)>,
) -> ResultOf<()> {
    let mut scope = host(|h| Ok(h.current(id).map_err(error)?.scope.clone()))?;
    scope.permissions.wake &= wake_target.is_some();
    let target = scope.target;
    #[cfg(windows)]
    let cursor_monitor = match target {
        Target::Physical(monitor) => Some(monitor),
        Target::VirtualDisplay(display) => Some(display_source(display)?),
        _ => None,
    };
    #[cfg(windows)]
    if let Some(monitor) = cursor_monitor {
        let tablet = matches!(target, Target::VirtualDisplay(_)) && scope.permissions.stylus;
        if !tablet && (scope.permissions.keyboard || scope.permissions.mouse) {
            host(|h| {
                if h.current(id).map_err(error)?.tier != Tier::OwnDevice {
                    return Err("Own device required".into());
                }
                let sink = match target {
                    Target::VirtualDisplay(display) => {
                        wd_input::DesktopSink::virtual_display(display, monitor)
                    }
                    _ => wd_input::DesktopSink::open(monitor),
                }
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
    }
    #[cfg(windows)]
    let mut observed = None;
    #[cfg(windows)]
    if let Target::Window(hwnd) | Target::Game(hwnd) = target {
        let mut sink = wd_input::WindowSink::open(hwnd).map_err(error)?;
        if config.station.is_some() && matches!(target, Target::Game(_)) {
            let (monitor, pid) = seats::station_window(hwnd)?;
            sink.bind_station(monitor, pid).map_err(error)?;
        }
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
    #[cfg(windows)]
    {
        let anchor = match &target {
            Target::Workspace(_) => guest
                .as_ref()
                .and_then(|(w, _)| w.overlay_window().ok())
                .map(|v| ("window", v)),
            Target::VirtualDisplay(display) => {
                display_source(*display).ok().map(|v| ("monitor", v))
            }
            _ => None,
        };
        if let Some((kind, handle)) = anchor {
            emit(json!({"session":hex::encode(id.0), "overlay_anchor":{(kind): handle}}));
        }
    }
    peer.send(&Message::Ready(
        id,
        target.clone(),
        config.profile.clone(),
        scope.permissions,
    ))
    .await
    .map_err(error)?;
    #[cfg(any(windows, target_os = "linux"))]
    let mut video = video::Requests::default();
    let origin = Instant::now();
    let _audio = sound::serve(id, audio, target.clone(), origin)?;
    #[cfg(target_os = "android")]
    let _ = (
        &config.profile,
        config.backend,
        config.chroma,
        config.fallback,
        &mut network,
    );
    let mut last_wake = None::<Instant>;
    loop {
        let next = tokio::time::timeout(Duration::from_secs(15), async {
            #[cfg(any(windows, target_os = "linux"))]
            let first = match video.next(peer).await? {
                video::Event::Command(msg) => msg,
                frame => return Ok(frame),
            };
            #[cfg(not(any(windows, target_os = "linux")))]
            let first = peer.read().await.map_err(error)?;
            let msg = peer
                .finish_upload(first, |u| {
                    host(|h| h.permit_upload(id, u).map_err(error)).is_ok()
                })
                .await
                .map_err(error)?;
            #[cfg(any(windows, target_os = "linux"))]
            let msg = video::Event::Command(msg);
            Ok::<_, String>(msg)
        })
        .await
        .map_err(error)??;
        if host(|h| h.current(id).map(|_| ()).map_err(error)).is_err() {
            return Ok(());
        }
        #[cfg(any(windows, target_os = "linux"))]
        let next = match next {
            video::Event::Command(msg) => msg,
            video::Event::Video(encoded) => {
                let (controlling, slot) = host(|h| h.frame_state(id).map_err(error))?;
                let marks = take_marks(id)?;
                #[cfg(windows)]
                let marks = {
                    let mut marks = marks;
                    if let Some((x, y)) = cursor_monitor.and_then(wd_input::DesktopSink::cursor) {
                        // Zero TTL is reserved for host pointer position. Host::observe
                        // rejects zero TTL from participants. Keep the v1.4 wire format.
                        marks.push(Spectator::Mark { x, y, ttl_ms: 0 });
                    }
                    marks
                };
                let view = Message::View {
                    pts_us: encoded.pts.saturating_duration_since(origin).as_micros() as u64,
                    stats: encoded.stats,
                    profile: encoded.profile,
                    chroma: config.chroma,
                    encoder: format!("{:?}", encoded.encoder),
                    loss_per_mille: encoded.loss,
                    controlling,
                    slot,
                    marks,
                };
                video.track_write(peer.queue_view(&view, &encoded.frame).map_err(error)?);
                continue;
            }
        };
        let result = match next {
            Message::Disconnect => return Ok(()),
            Message::Input(event) => host(|h| h.input(id, event).map_err(error)),
            Message::Wake(request) => {
                // Never use the caller's bytes as a destination. Zero is a request,
                // 1 or 2 in the first byte acknowledges a send or refusal.
                let result = if request != [0; 6]
                    || last_wake.is_some_and(|t| t.elapsed() < Duration::from_secs(10))
                {
                    Err("Wake request denied".into())
                } else {
                    last_wake = Some(Instant::now());
                    host(|h| h.wake_saved(id, wake_target).map_err(error))
                };
                let mut status = [0; 6];
                status[0] = if result.is_ok() { 1 } else { 2 };
                peer.send(&Message::Wake(status)).await.map_err(error)?;
                result
            }
            Message::Overlay(mark) => host(|h| {
                h.observe(id, &mark).map_err(error)?;
                if !matches!(mark, Spectator::RequestControl) {
                    let mut queues = MARKS.lock().map_err(error)?;
                    for link in h.indicators() {
                        if link.session.id == id
                            || link.suspended
                            || link.session.scope.target != target
                        {
                            continue;
                        }
                        let q = queues.entry(link.session.id).or_default();
                        if matches!(mark, Spectator::Pointer { .. }) {
                            q.retain(|(_, m)| !matches!(m, Spectator::Pointer { .. }));
                        }
                        if q.len() >= 64 {
                            q.pop_front();
                        }
                        q.push_back((Instant::now(), mark.clone()));
                    }
                }
                emit(json!({"session":hex::encode(id.0),"overlay":mark}));
                Ok(())
            }),
            Message::File { name, data, drag } => host(|h| {
                h.permit_upload(
                    id,
                    &wd_session::Upload::File {
                        name: name.clone(),
                        drag,
                    },
                )
                .map_err(error)?;
                let parent = INBOX
                    .lock()
                    .map_err(error)?
                    .clone()
                    .ok_or("No file inbox")?;
                let dir = parent.join(hex::encode(id.0));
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
            Message::Clipboard { image, data } => {
                host(|h| h.store_clipboard(id, image, data).map_err(error))
            }
            Message::Ping(n) => {
                #[cfg(any(windows, target_os = "linux"))]
                let n = video.pong(n);
                tokio::time::timeout(Duration::from_secs(5), peer.send(&Message::Pong(n)))
                    .await
                    .map_err(error)?
                    .map_err(error)?;
                Ok(())
            }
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
                if !video.running() {
                    let target = target.clone();
                    let config = config.clone();
                    #[cfg(windows)]
                    let guest = guest.as_ref().map(|(w, _)| w.clone());
                    video.start(move || {
                        capture(
                            target,
                            &config,
                            #[cfg(windows)]
                            guest,
                        )
                    })?;
                }
                host(|h| h.current(id).map(|_| ()).map_err(error))?;
                video.submit(network(), matches!(next, Message::RequestIdr))?;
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
    let shutdown = STOP.subscribe();
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let run = async {
            let (peer, id, target, profile, permissions) = until_stopped(shutdown.clone(), async {
                let socket =
                    tokio::time::timeout(Duration::from_secs(10), Socket::dial(addr, cert))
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
                let Message::Ready(id, target, profile, permissions) =
                    tokio::time::timeout(Duration::from_secs(10), peer.read())
                        .await
                        .map_err(error)?
                        .map_err(error)?
                else {
                    return Err("Access denied".into());
                };
                profile.validate().map_err(error)?;
                Ok((peer, id, target, profile, permissions))
            })
            .await?;
            let (mut peer, link) = peer.with_audio().map_err(error)?;
            let audio = sound::Controls::new(permissions.clone());
            let _audio = sound::client(id, link, audio.clone())?;
            let (sender, mut queue) = mpsc::channel(128);
            let frames = FrameSlot::default();
            let (cancel, stop) = tokio::sync::oneshot::channel();
            {
                let trust = TRUST.lock().map_err(error)?;
                if trust.pinned(expected).map_err(error)? != Some(peer.keys.fingerprint()) {
                    return Err("Pin changed".into());
                }
                let mut clients = CLIENTS.lock().map_err(error)?;
                if shutdown.has_changed().unwrap_or(true) {
                    return Err("Connection cancelled".into());
                }
                if clients.contains_key(&id) {
                    return Err("Session ID in use".into());
                }
                clients.insert(
                    id,
                    Client {
                        remote: expected,
                        audio: audio.clone(),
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
            emit(
                json!({"session":session,"target":target,"permissions":permissions,"ready":profile,"remote":hex::encode(expected.0)}),
            );
            let result = tokio::select! {
                biased;
                _=stop=>{
                    let _=tokio::time::timeout(Duration::from_millis(250),peer.send(&Message::Disconnect)).await;
                    Ok(())
                }
                result=client_loop(&mut peer,&mut queue,id,addr,&frames,&audio)=>result
            };

            remove_client(id, &frames)?;
            emit(json!({"disconnected":session}));
            result
        };
        let res = runtime().and_then(|rt| rt.block_on(run));
        if let Err(e) = res {
            let _ = tx.send(Err(e.clone()));
            if !shutdown.has_changed().unwrap_or(true) {
                emit(json!({"error":e}));
            }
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
        let mut moves = MOVES.lock().map_err(error)?;
        if let Some(i) = moves.iter().position(|m| m.display == id) {
            let _ = moves.remove(i).window.restore();
            sound::moved();
        }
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
            let app = ws
                .approve(path.trim().trim_matches('"').into())
                .map_err(|e| {
                    format!("Укажите полный путь к существующему файлу приложения. {e}")
                })?;
            ws.launch(id, app).map_err(|e| format!("Песочница не смогла запустить приложение. Для обычной игры выберите «Игра на новом мониторе». {e}"))?;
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
    struct Placement {
        display: u64,
        window: wd_workspace::WindowTransfer,
        station: bool,
    }
    static MOVES: Mutex<Vec<Placement>> = Mutex::new(Vec::new());
    #[cfg(windows)]
    pub fn place(display: u64, hwnd: u64, station: bool) -> ResultOf<()> {
        let mut moves = MOVES.lock().map_err(error)?;
        if moves
            .iter()
            .any(|m| m.display == display || m.window.assigned(hwnd))
        {
            return Err("Окно или монитор уже используется".into());
        }
        let mut window = wd_workspace::WindowTransfer::default();
        window
            .place(hwnd, display_source(display)?)
            .map_err(|e| e.to_string())?;
        moves.push(Placement {
            display,
            window,
            station,
        });
        if !station {
            sound::moved();
        }
        Ok(())
    }
    #[cfg(windows)]
    pub(super) fn station_window(hwnd: u64) -> ResultOf<(u64, u32)> {
        let moves = MOVES.lock().map_err(error)?;
        let m = moves
            .iter()
            .find(|m| m.station && m.window.assigned(hwnd))
            .ok_or("Окно рабочего места закрыто")?;
        Ok((display_source(m.display)?, m.window.pid().map_err(error)?))
    }
    pub(super) fn transferred(display: u64) -> ResultOf<u32> {
        MOVES
            .lock()
            .map_err(error)?
            .iter()
            .find(|m| m.display == display)
            .ok_or("No transferred window")?
            .window
            .pid()
            .map_err(error)
    }
    pub fn transfer(from: u64, to: u64, restore: bool) -> ResultOf<()> {
        let mut moves = MOVES.lock().map_err(error)?;
        let hwnd = if restore {
            let index = moves
                .iter()
                .rposition(|m| !m.station)
                .ok_or("Нет перенесённых окон")?;
            let result = moves[index].window.restore();
            if result.is_ok() || moves[index].window.pid().is_err() {
                moves.remove(index);
            }
            result.map_err(error)?
        } else {
            if moves.iter().any(|m| m.display == to) {
                return Err("Сначала верните предыдущее окно".into());
            }
            let display = WS.lock().map_err(error)?.source(to).map_err(error)?;
            let mut window = wd_workspace::WindowTransfer::default();
            let hwnd = window.send(from, display).map_err(|e| e.to_string())?;
            moves.push(Placement {
                display: to,
                window,
                station: false,
            });
            hwnd
        };
        sound::moved();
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
        .filter(|v| {
            v["info"]["props"]["media.class"] == "Video/Source"
                && v["info"]["props"]["node.name"].is_string()
        })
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
    software: bool,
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
            let start = Instant::now();
            let native = if frame.keyframe || !self.software {
                crate::texture::present(id, profile, &frame.data, false)
            } else {
                None
            };
            if let Some(texture) = native {
                self.software = false;
                self.decoder = None;
                stats.decode_us = wd_session::micros(start.elapsed());
                *self.slot.lock().map_err(error)? = Some(PendingFrame {
                    stats: stats.clone(),
                    bgra: None,
                    ready: Instant::now(),
                });
                return Ok(Some(texture));
            }
            self.software = true;
            if !frame.keyframe && self.decoder.is_none() {
                return Err("Missing decoder reference".into());
            }
            if self.decoder.as_ref().is_none_or(|d| d.chroma != chroma) {
                self.decoder = Some(
                    wd_codec::Ffmpeg::new(wd_codec::Backend::Software, profile.clone(), chroma)
                        .map_err(error)?,
                )
            }
            let codec = self.decoder.as_mut().ok_or("Decoder unavailable")?;
            codec.reconfigure(profile.clone()).map_err(error)?;
            let pixels = codec.decode(frame).map_err(error)?;
            stats.decode_us = wd_session::micros(start.elapsed());
            stats.render_us = 0;
            let ready = Instant::now();
            let texture = crate::texture::present(id, profile, &pixels.bgra, true);
            *self.slot.lock().map_err(error)? = Some(PendingFrame {
                stats: stats.clone(),
                bgra: texture.is_none().then_some(pixels.bgra),
                ready,
            });
            Ok(texture)
        }
    }
}
enum Packet {
    Header(Message),
    Video(wd_codec::AccessUnit),
}

// Ping/Pong echo an opaque u64. Tag the high byte to distinguish feedback
// from legacy millisecond timestamps. A 24-bit sample covers the 10s timeout.
const RTT_TAG: u64 = 0xD1;
const LEGACY_WINDOW: u8 = 3;
const WAN_WINDOW: u8 = 6;
// Probe once on the encrypted channel. A legacy host simply echoes the
// entire nonce. Only the exact tagged response enables additional credits.
const WINDOW_PROBE: u64 = 0xD257_4406;
const WINDOW_ACK: u64 = 0xD357_4406;
fn window_reply(nonce: u64) -> u64 {
    if nonce >> 32 == WINDOW_PROBE {
        (WINDOW_ACK << 32) | (nonce & 0xFFFF_FFFF)
    } else {
        nonce
    }
}

#[derive(Default)]
struct DeliveryWindow {
    negotiated: bool,
    recent: [u32; 6],
}
impl DeliveryWindow {
    fn observe(&mut self, sent: u64, reply: u64, rtt: u32) -> ResultOf<()> {
        if sent != reply {
            if window_reply(sent) != reply {
                return Err("Heartbeat mismatch".into());
            }
            self.negotiated = true;
        }
        self.recent.rotate_right(1);
        self.recent[0] = rtt.max(1);
        Ok(())
    }

    fn limit(&self) -> u8 {
        if self.negotiated {
            WAN_WINDOW
        } else {
            LEGACY_WINDOW
        }
    }

    // Start conservatively. With four or more samples, ignore the fastest
    // outlier as well: one unusually short RTT can otherwise starve a WAN
    // stream for the next five heartbeats and trigger false congestion.
    fn path_rtt(&self) -> Option<u32> {
        if !self.negotiated || self.recent[1] == 0 {
            return None;
        }
        let mut samples = self.recent;
        let count = samples.iter().take_while(|&&v| v != 0).count();
        samples[..count].sort_unstable();
        Some(samples[usize::from(count >= 4)])
    }

    fn congested(&self) -> bool {
        // Use the same threshold as TCP ABR, and ignore an isolated slow Pong.
        self.path_rtt().is_some_and(|floor| {
            self.recent[..2]
                .iter()
                .all(|&rtt| rtt > floor.saturating_add(35_000))
        })
    }
}

fn heartbeat(now_ms: u64, rtt_us: u32) -> u64 {
    (RTT_TAG << 56) | (u64::from(rtt_us.min(0xFF_FFFF)) << 32) | (now_ms & 0xFFFF_FFFF)
}

// Mux has one persistent reader. These receive calls wait on its channel and
// consume one whole record, so selecting an outgoing input cannot split a read.
async fn packet(peer: &mut Peer<wd_net::Mux>, video: bool) -> ResultOf<Packet> {
    if video {
        peer.frame().await.map(Packet::Video).map_err(error)
    } else {
        peer.read().await.map(Packet::Header).map_err(error)
    }
}

async fn client_loop(
    peer: &mut Peer<wd_net::Mux>,
    queue: &mut mpsc::Receiver<Request>,
    id: SessionId,
    addr: std::net::SocketAddr,
    slot: &FrameSlot,
    audio: &sound::Controls,
) -> ResultOf<()> {
    let session = hex::encode(id.0);
    let mut display = Display {
        slot,
        #[cfg(not(target_os = "android"))]
        decoder: None,
        software: false,
    };
    let mut last_rtt = 0u32;
    let mut jitter = 0;
    let mut ping = None::<(u64, Instant)>;
    let mut window = DeliveryWindow::default();
    let mut probe = true;
    let mut next_ping = tokio::time::Instant::now();
    let mut header = None;
    let mut outstanding = 0u8;
    let mut resync = false;
    let mut waking = false;
    let mut deadline = tokio::time::Instant::now();
    loop {
        let waiting = ping.is_some() || outstanding != 0 || waking;
        let request = tokio::select! {
            _ = tokio::time::sleep_until(deadline), if waiting => return Err("Video or heartbeat timed out".into()),
            _ = tokio::time::sleep_until(next_ping), if ping.is_none() => {
                let now = wd_session::now_ms();
                let nonce = if std::mem::take(&mut probe) {
                    (WINDOW_PROBE << 32) | (now & 0xFFFF_FFFF)
                } else {
                    heartbeat(now, last_rtt)
                };
                Request::Send(Message::Ping(nonce))
            },
            request = queue.recv() => match request {
                Some(r) => r,
                None => return Ok(()),
            },
            received = packet(peer, header.is_some()), if waiting => {
                match received? {
                    Packet::Header(Message::Wake(status)) if waking => {
                        waking = false;
                        emit(json!({"session":session, "wake_sent":status[0] == 1}));
                    }
                    Packet::Header(Message::Pong(v)) => {
                        let Some((n,start)) = ping.take() else { return Err("Unexpected heartbeat".into()) };
                        let rtt = wd_session::micros(start.elapsed());
                        window.observe(n, v, rtt)?;
                        jitter = if last_rtt == 0 { 0 } else { last_rtt.abs_diff(rtt) };
                        last_rtt = rtt;
                        let interval = if outstanding == 0 { 2000 } else if window.negotiated { 150 } else { 250 };
                        next_ping = tokio::time::Instant::now() + Duration::from_millis(interval);
                    }
                    Packet::Header(view @ Message::View { .. }) if outstanding > 0 => header = Some(view),
                    Packet::Video(frame) => {
                        let Some(Message::View { pts_us,mut stats,profile,chroma,encoder,loss_per_mille,
                            controlling,slot:pad,marks }) = header.take() else { return Err("Missing frame header".into()) };
                        if frame.sequence != stats.frame { return Err("Frame mismatch".into()); }
                        outstanding -= 1;
                        // TCP displays the latest local round trip. Only QUIC
                        // has fresh transport statistics from the sender.
                        if loss_per_mille.is_none() || stats.rtt_us == 0 {
                            stats.rtt_us = last_rtt;
                            stats.jitter_us = jitter;
                        }
                        let keyframe = frame.keyframe;
                        if resync && !keyframe {
                            // Refill the credit ourselves: Dart only requests a
                            // successor for frames which actually reached it.
                            peer.send(&Message::NextFrame).await.map_err(error)?;
                            outstanding += 1;
                            continue;
                        }
                        let texture = match display.output_frame(chroma, id, frame, &profile, &mut stats) {
                            Ok(texture) => texture,
                            Err(_) if !keyframe && display.software => {
                                peer.send(&Message::RequestIdr).await.map_err(error)?;
                                outstanding += 1;
                                resync = true;
                                continue;
                            }
                            Err(e) => return Err(e),
                        };
                        resync = false;
                        audio.video(pts_us);
                        emit(json!({
                            "session":session, "texture":texture, "software":display.software,
                            "encoder":encoder, "loss":loss_per_mille, "control":controlling,
                            "slot":pad, "marks":marks, "profile":profile, "chroma":chroma,
                            "telemetry":stats, "ms":stats.milliseconds(), "latency":latency(&stats),
                            "window_rtt_us":window.path_rtt(), "congested":window.congested()
                        }));
                    }
                    _ => return Err("Unexpected stream response".into()),
                }
                deadline = tokio::time::Instant::now() + Duration::from_secs(10);
                continue;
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
        match &msg {
            Message::NextFrame | Message::RequestIdr => {
                if outstanding >= window.limit() {
                    continue;
                }
                if outstanding == 0 && ping.is_none() {
                    next_ping =
                        next_ping.min(tokio::time::Instant::now() + Duration::from_millis(250));
                }
                outstanding += 1;
            }
            Message::Ping(n) => ping = Some((*n, Instant::now())),
            Message::Wake(_) if waking => continue,
            Message::Wake(_) => waking = true,
            _ => {}
        }
        if !waiting {
            deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        }
        peer.send(&msg).await.map_err(error)?;
        if matches!(msg, Message::Disconnect) {
            return Ok(());
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(any(windows, target_os = "linux"))]
    async fn tcp_pair() -> (Peer<wd_net::Mux>, Peer<wd_net::Mux>, std::net::SocketAddr) {
        #[derive(Default)]
        struct Store(HashMap<String, wd_crypto::Secret>);
        impl wd_crypto::Vault for Store {
            fn load(&self, name: &str) -> Result<Option<wd_crypto::Secret>, wd_crypto::Error> {
                Ok(self.0.get(name).cloned())
            }
            fn save(&mut self, name: &str, data: &[u8]) -> Result<(), wd_crypto::Error> {
                self.0
                    .insert(name.into(), wd_crypto::Secret::new(data.to_vec()));
                Ok(())
            }
        }
        let a = Identity::generate();
        let b = Identity::generate();
        let mut trust = Trust(Store::default());
        for d in [&a, &b] {
            trust.approve(d.id, None, d.public()).unwrap();
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (client, server) = tokio::join!(Socket::dial(addr, None), listener.accept());
        let socket = Socket::Tcp(wd_net::tcp(server.unwrap().0).unwrap());
        let (client, server) = tokio::join!(
            wd_session::connect(client.unwrap(), &a, b.id, true, &trust, |_| {}),
            wd_session::connect(socket, &b, a.id, false, &trust, |_| {})
        );
        let (client, _a) = client.unwrap().with_audio().unwrap();
        let (server, _b) = server.unwrap().with_audio().unwrap();
        (client, server, addr)
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn window_requires_explicit_ack_and_filters_spikes() {
        let probe = (WINDOW_PROBE << 32) | 12345;
        let mut client = DeliveryWindow::default();
        let mut host = video::Requests::default();
        let regular = heartbeat(98, 40_000);
        assert_eq!(host.pong(regular), regular);
        assert_eq!(host.pong(123), 123);
        assert!(client.observe(probe, host.pong(probe) ^ 1, 40_000).is_err());
        assert!(client.observe(regular, regular ^ 1, 40_000).is_err());
        client.observe(probe, probe, 40_000).unwrap();
        client.observe(regular, regular, 75_000).unwrap();
        assert_eq!(client.limit(), LEGACY_WINDOW);
        assert_eq!(client.path_rtt(), None);

        let mut client = DeliveryWindow::default();
        client.observe(probe, host.pong(probe), 40_000).unwrap();
        assert_eq!(client.path_rtt(), None);
        assert_eq!(client.limit(), WAN_WINDOW);
        client.observe(regular, regular, 140_000).unwrap();
        assert_eq!(client.path_rtt(), Some(40_000));
        assert!(!client.congested());
        client.observe(regular, regular, 110_000).unwrap();
        assert!(client.congested());
        for _ in 0..6 {
            client.observe(regular, regular, 75_000).unwrap();
        }
        assert_eq!(client.path_rtt(), Some(75_000));
        assert!(!client.congested());
        client.observe(regular, regular, 5_000).unwrap();
        assert_eq!(client.path_rtt(), Some(75_000));
        client.observe(regular, regular, 5_000).unwrap();
        assert_eq!(client.path_rtt(), Some(5_000));
    }

    #[test]
    fn wan_window_survives_a_fast_outlier_but_reacts_to_a_queue() {
        let mut window = DeliveryWindow {
            negotiated: true,
            ..Default::default()
        };
        for rtt in [60_000, 61_000, 59_000, 24_000, 60_000, 84_000] {
            window.observe(1, 1, rtt).unwrap();
        }
        assert_eq!(window.path_rtt(), Some(59_000));
        assert!(!window.congested());
        window.observe(1, 1, 120_000).unwrap();
        assert!(!window.congested());
        window.observe(1, 1, 115_000).unwrap();
        assert!(window.congested());
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[tokio::test]
    async fn encrypted_input_passes_blocked_video_without_starting_another_frame() {
        let (mut client, mut server, _) = tcp_pair().await;
        let mut video = video::Requests::default();
        let (release, stalled) = tokio::sync::oneshot::channel();
        video.track_write(stalled);
        client.send(&Message::Ping(7)).await.unwrap();
        client.send(&Message::NextFrame).await.unwrap();
        let start = Instant::now();
        for dy in 1..=64 {
            client
                .send(&Message::Input(wd_input::Input::Wheel(dy)))
                .await
                .unwrap();
            assert!(matches!(
                video.next(&mut server).await.unwrap(),
                video::Event::Command(Message::Input(wd_input::Input::Wheel(n))) if n == dy
            ));
        }
        eprintln!(
            "64 encrypted input events with video write held: {:?}",
            start.elapsed()
        );
        release.send(Ok(())).unwrap();
        assert!(matches!(
            video.next(&mut server).await.unwrap(),
            video::Event::Command(Message::Ping(7))
        ));
        assert!(matches!(
            video.next(&mut server).await.unwrap(),
            video::Event::Command(Message::NextFrame)
        ));

        // A failed or abandoned write must stop the stream, even with credits.
        let (release, stalled) = tokio::sync::oneshot::channel();
        video.track_write(stalled);
        client.send(&Message::NextFrame).await.unwrap();
        release
            .send(Err(std::io::ErrorKind::BrokenPipe.into()))
            .unwrap();
        assert!(video.next(&mut server).await.is_err());
        let (release, stalled) = tokio::sync::oneshot::channel();
        video.track_write(stalled);
        drop(release);
        assert!(video.next(&mut server).await.is_err());
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[tokio::test]
    async fn encrypted_window_is_bounded_and_allows_input() {
        for limit in [LEGACY_WINDOW, WAN_WINDOW] {
            let (mut client, mut server, _) = tcp_pair().await;
            let mut video = video::Requests::default();
            video.due = Instant::now() + Duration::from_secs(5);
            if limit == WAN_WINDOW {
                let nonce = WINDOW_PROBE << 32 | 3;
                client.send(&Message::Ping(nonce)).await.unwrap();
                let video::Event::Command(Message::Ping(v)) =
                    video.next(&mut server).await.unwrap()
                else {
                    panic!("missing window probe")
                };
                server.send(&Message::Pong(video.pong(v))).await.unwrap();
                assert!(
                    matches!(client.read().await.unwrap(), Message::Pong(n) if n == window_reply(nonce))
                );
            }
            for _ in 0..limit {
                client.send(&Message::NextFrame).await.unwrap();
            }
            client
                .send(&Message::Input(wd_input::Input::Wheel(1)))
                .await
                .unwrap();
            assert!(matches!(
                video.next(&mut server).await.unwrap(),
                video::Event::Command(Message::Input(wd_input::Input::Wheel(1)))
            ));
            client.send(&Message::NextFrame).await.unwrap();
            assert!(
                matches!(video.next(&mut server).await, Err(e) if e == "Too many frame requests")
            );
        }
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[tokio::test]
    #[ignore = "local timing benchmark, run with --release --ignored --nocapture"]
    async fn encrypted_rtt_during_capture_stall() {
        let (mut client, mut server, _) = tcp_pair().await;
        let mut video = video::Requests::default();
        let (release, stalled) = std::sync::mpsc::channel();
        video
            .start(move || {
                let _ = stalled.recv_timeout(Duration::from_secs(5));
                Err("test capture stopped".into())
            })
            .unwrap();
        video.submit(None, false).unwrap();
        let mut samples = Vec::new();
        for n in 0..110 {
            let start = Instant::now();
            client.send(&Message::Ping(n)).await.unwrap();
            let video::Event::Command(Message::Ping(v)) = video.next(&mut server).await.unwrap()
            else {
                panic!("missed ping")
            };
            server.send(&Message::Pong(v)).await.unwrap();
            assert!(matches!(client.read().await.unwrap(), Message::Pong(v) if n == v));
            if n >= 10 {
                samples.push(start.elapsed().as_micros());
            }
        }
        release.send(()).unwrap();
        samples.sort_unstable();
        println!(
            "TCP loopback RTT with capture blocked: p50 {} us, p95 {} us",
            samples[50], samples[95]
        );
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[tokio::test]
    async fn input_reaches_peer_while_video_is_outstanding() {
        let (mut client, mut server, addr) = tcp_pair().await;
        let (tx, mut rx) = mpsc::channel(8);
        let frames = FrameSlot::default();
        let audio = sound::Controls::new(Default::default());
        let run = client_loop(
            &mut client,
            &mut rx,
            SessionId([1; 16]),
            addr,
            &frames,
            &audio,
        );
        let check = async {
            let Message::Ping(n) = server.read().await.unwrap() else {
                panic!("missing ping")
            };
            server.send(&Message::Pong(n)).await.unwrap();
            tx.send(Request::Send(Message::NextFrame)).await.unwrap();
            let mut video = video::Requests::default();
            video.due = Instant::now() + Duration::from_secs(5);
            // Withhold the frame until the input arrives. A synchronous
            // request/response client cannot make progress here.
            tx.send(Request::Send(Message::Input(wd_input::Input::Wheel(120))))
                .await
                .unwrap();
            assert!(matches!(
                video.next(&mut server).await.unwrap(),
                video::Event::Command(Message::Input(wd_input::Input::Wheel(120)))
            ));
            video.due = Instant::now();
            assert!(matches!(
                video.next(&mut server).await.unwrap(),
                video::Event::Command(Message::NextFrame)
            ));
            // Hold the capture worker at startup until another input and a
            // heartbeat have passed through the encrypted TCP connection.
            let (release, stalled) = std::sync::mpsc::channel();
            video
                .start(move || {
                    let _ = stalled.recv_timeout(Duration::from_secs(3));
                    Err("test capture stopped".into())
                })
                .unwrap();
            video.submit(None, false).unwrap();
            tx.send(Request::Send(Message::RequestIdr)).await.unwrap();
            tx.send(Request::Send(Message::Input(wd_input::Input::Wheel(-120))))
                .await
                .unwrap();
            tx.send(Request::Send(Message::Ping(42))).await.unwrap();
            assert!(matches!(
                video.next(&mut server).await.unwrap(),
                video::Event::Command(Message::Input(wd_input::Input::Wheel(-120)))
            ));
            assert!(matches!(
                video.next(&mut server).await.unwrap(),
                video::Event::Command(Message::Ping(42))
            ));
            server.send(&Message::Pong(42)).await.unwrap();
            release.send(()).unwrap();
            assert!(matches!(video.next(&mut server).await, Err(e) if e == "test capture stopped"));
            assert!(matches!(
                video.next(&mut server).await.unwrap(),
                video::Event::Command(Message::RequestIdr)
            ));
            tx.send(Request::Send(Message::Disconnect)).await.unwrap();
        };
        tokio::time::timeout(Duration::from_secs(2), async {
            let (result, ()) = tokio::join!(run, check);
            result.unwrap();
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn cancellation_drops_pending_sockets_without_affecting_restart() {
        use tokio::io::AsyncReadExt;
        let (stop, first) = tokio::sync::watch::channel(());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let pending = until_stopped(first, async move {
            let (mut socket, _) = listener.accept().await.map_err(error)?;
            socket.read_u8().await.map_err(error)
        });
        let remote = async {
            let mut socket = tokio::net::TcpStream::connect(addr).await.unwrap();
            stop.send_replace(());
            assert!(socket.read_u8().await.is_err());
        };
        tokio::time::timeout(Duration::from_secs(2), async {
            let (result, ()) = tokio::join!(pending, remote);
            assert_eq!(result, Err("Connection cancelled".into()));
        })
        .await
        .unwrap();
        assert_eq!(
            until_stopped(stop.subscribe(), async { Ok(7) }).await,
            Ok(7)
        );
    }

    #[test]
    #[cfg(not(target_os = "android"))]
    fn native_renderer_borrows_packet_and_bypasses_software_decode() {
        use crate::texture::{present, wd_texture_submit};
        use std::sync::atomic::AtomicUsize;
        static PACKET: AtomicUsize = AtomicUsize::new(0);
        extern "C" fn submit(
            _session: *const u8,
            kind: u32,
            width: u32,
            height: u32,
            bytes: *const u8,
            len: usize,
        ) -> i64 {
            PACKET.store(bytes as usize, Ordering::Relaxed);
            if (kind, width, height, len) == (1, 1280, 720, 4) {
                37
            } else {
                -1
            }
        }
        let profile = VideoProfile {
            width: 1280,
            height: 720,
            fps: 120,
            codec: Codec::H264,
            max_kbps: 8000,
            adaptive: true,
        };
        let id = SessionId([22; 16]);
        let data = vec![0, 0, 1, 9];
        let packet = data.as_ptr() as usize;
        let frame = wd_codec::AccessUnit {
            sequence: 15,
            keyframe: true,
            data,
        };
        let slot = FrameSlot::default();
        let mut output = Display {
            slot: &slot,
            decoder: None,
            software: false,
        };
        let mut stats = Telemetry {
            frame: 15,
            capture_us: 10,
            encode_us: 20,
            rtt_us: 40,
            jitter_us: 10,
            decode_us: 0,
            render_us: 0,
            bitrate_kbps: 8000,
            reason: AbrReason::Stable,
        };
        wd_texture_submit(Some(submit));
        let texture = output.output_frame(Chroma::Yuv420, id, frame, &profile, &mut stats);
        wd_texture_submit(None);
        assert_eq!(texture.unwrap(), Some(37));
        assert_eq!(PACKET.load(Ordering::Relaxed), packet);
        assert!(output.decoder.is_none() && !output.software);
        assert!(slot.lock().unwrap().as_ref().unwrap().bgra.is_none());
        assert_eq!(present(id, &profile, &[0; 4], false), None);
    }

    #[test]
    fn bounded_listener_grace_and_invalid_profiles() {
        let config = r#"{"width":1280,"height":720,"fps":144,"codec":"H264","max_kbps":6000,"adaptive":true,"grace":990}"#;
        assert_eq!(
            StreamConfig::from_json(config).unwrap().grace,
            Duration::from_secs(300)
        );
        assert!(StreamConfig::from_json(&config.replace("1280", "1279")).is_err());
    }
    #[test]
    #[cfg(not(target_os = "android"))]
    fn expired_marks_are_not_replayed() {
        let id = SessionId([22; 16]);
        MARKS.lock().unwrap().insert(
            id,
            [
                (
                    Instant::now() - Duration::from_secs(2),
                    Spectator::Mark {
                        x: 0.2,
                        y: 0.2,
                        ttl_ms: 1000,
                    },
                ),
                (Instant::now(), Spectator::Pointer { x: 0.4, y: 0.1 }),
            ]
            .into_iter()
            .collect(),
        );
        assert!(take_marks(SessionId([33; 16])).unwrap().is_empty());
        assert_eq!(
            take_marks(id).unwrap(),
            [Spectator::Pointer { x: 0.4, y: 0.1 }]
        );
        assert!(take_marks(id).unwrap().is_empty());
    }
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
                audio: sound::Controls::new(Default::default()),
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
