//! The link and the codec run independently of request-driven video. Only
//! local commands can select devices, mute the host or enable client capture.
use super::*;
use serde::Deserialize;
#[cfg(not(target_os = "android"))]
use std::sync::atomic::AtomicU64;
use wd_audio::{Device, Encoder, Packet, Playback, Playout, Port, Voice};
use wd_session::{AudioLink, Sound};

#[derive(Clone, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
struct Settings {
    profile: AudioProfile,
    listen: bool,
    microphone: bool,
    pressed: bool,
    muted: bool,
    volume: f32,
    active: bool,
    mixer: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            profile: Default::default(),
            listen: false,
            microphone: false,
            pressed: false,
            muted: false,
            volume: 1.,
            active: true,
            mixer: false,
        }
    }
}
impl Settings {
    fn talking(&self) -> bool {
        self.microphone && self.active && (!self.profile.ptt || self.pressed)
    }
    fn validate(&self, p: &Permissions) -> ResultOf<()> {
        self.profile.validate().map_err(error)?;
        if self.profile.channels == 1
            || (cfg!(target_os = "android") && self.profile.channels != 2)
            || !(0.0..=1.0).contains(&self.volume)
            || self.listen && !p.audio
            || self.microphone && !p.microphone
        {
            return Err("Invalid or unauthorized audio settings".into());
        }
        Ok(())
    }
}
#[derive(Clone)]
pub struct Controls {
    rights: Permissions,
    settings: Arc<Mutex<Settings>>,
    video: Arc<Mutex<Option<(u64, Instant)>>>,
}
impl Controls {
    pub fn new(rights: Permissions) -> Self {
        Self {
            rights,
            settings: Default::default(),
            video: Default::default(),
        }
    }
    pub fn video(&self, pts: u64) {
        if let Ok(mut v) = self.video.lock() {
            *v = Some((pts, Instant::now()))
        }
    }
    fn clock(&self) -> Option<u64> {
        let (pts, t) = (*self.video.lock().ok()?)?;
        (t.elapsed() < Duration::from_secs(1))
            .then(|| pts.saturating_add(t.elapsed().as_micros() as u64))
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    audio_blocked: bool,
    mic_blocked: bool,
    local_mute: bool,
}
pub fn configure(id: SessionId, profile: &str) -> ResultOf<()> {
    let value: serde_json::Value = serde_json::from_str(profile).map_err(error)?;
    if let Some(policy) = value.get("host") {
        let p: Policy = serde_json::from_value(policy.clone()).map_err(error)?;
        if !cfg!(windows) && p.local_mute {
            return Err("WASAPI required".into());
        }
        host(|h| {
            h.audio_policy(id, p.audio_blocked, p.mic_blocked, p.local_mute)
                .map_err(error)
        })?;
        changed();
        return Ok(());
    }
    let opts: Settings = if value.get("profile").is_some() {
        serde_json::from_value(value).map_err(error)?
    } else {
        Settings {
            listen: true,
            profile: serde_json::from_value(value).map_err(error)?,
            ..Default::default()
        }
    };
    let clients = CLIENTS.lock().map_err(error)?;
    let c = &clients.get(&id).ok_or("Session has ended")?.audio;
    opts.validate(&c.rights)?;
    if opts.active {
        wd_audio::select(id, opts.mixer)
    }
    *c.settings.lock().map_err(error)? = opts;
    Ok(())
}

pub struct Worker(Arc<AtomicBool>);
impl Drop for Worker {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release)
    }
}
fn spawn(
    id: SessionId,
    task: impl FnOnce(&AtomicBool) -> ResultOf<()> + Send + 'static,
) -> ResultOf<Worker> {
    let flag = Arc::new(AtomicBool::new(false));
    let stop = flag.clone();
    thread::Builder::new()
        .name("wd-audio".into())
        .spawn(move || {
            if let Err(e) = task(&stop) {
                if !stop.load(Ordering::Acquire) {
                    emit(json!({"session":hex::encode(id.0),"audio_error":e}))
                }
            }
        })
        .map_err(error)?;
    Ok(Worker(flag))
}
struct Capture {
    device: Device,
    // The device must close before a cable can be leased to another seat.
    #[cfg(windows)]
    lease: Option<Arc<wd_audio::Cable>>,
    enc: Encoder,
    pcm: Vec<f32>,
    seq: u64,
    pts: u64,
    step: u64,
}
impl Capture {
    fn new(port: Port, p: &AudioProfile) -> ResultOf<Self> {
        Ok(Self {
            device: Device::open(port, p.channels).map_err(error)?,
            #[cfg(windows)]
            lease: None,
            enc: Encoder::new(p).map_err(error)?,
            pcm: vec![0.; p.samples() * p.channels as usize],
            seq: 0,
            pts: 0,
            step: p.frame_us.into(),
        })
    }
    fn send(&mut self, link: &mut AudioLink, epoch: u64, now: u64) -> ResultOf<()> {
        if self.seq == 0 || self.pts.abs_diff(now) > 60000 {
            self.pts = now;
        }
        let pkt = Packet {
            seq: self.seq,
            pts_us: self.pts,
            opus: self.enc.encode(&self.pcm).map_err(error)?,
        };
        self.seq += 1;
        self.pts += self.step;
        link.send(&Sound::Frame(epoch, pkt)).map_err(error)
    }
}
struct Microphone {
    capture: Capture,
    voice: Voice,
    reference: Option<wd_audio::Reference>,
}
impl Microphone {
    fn open(p: &AudioProfile) -> ResultOf<Self> {
        Ok(Self {
            capture: Capture::new(Port::Microphone, &p.voice())?,
            reference: p.aec.then(wd_audio::reference).transpose().map_err(error)?,
            voice: Voice::new(
                p.aec,
                p.rnnoise,
                wd_audio::DEVICE_US.load(Ordering::Relaxed) as usize / 1000,
            ),
        })
    }
    fn tick(&mut self, link: &mut AudioLink, epoch: u64, now: u64) -> ResultOf<()> {
        let c = &mut self.capture;
        c.device.tick().map_err(error)?;
        if c.device.input.slots() < 480 {
            return Ok(());
        }
        let mut near = [0.; 480];
        let mut far = [0.; 480];
        let _ = c.device.input.pop_partial_slice(&mut near);
        if let Some(reference) = &mut self.reference {
            while reference.slots() > 960 {
                let _ = reference.pop_partial_slice(&mut far);
            }
            let _ = reference.pop_partial_slice(&mut far);
        }
        self.voice.process(&mut near, &far);
        for samples in near.chunks_exact(c.pcm.len()) {
            c.pcm.copy_from_slice(samples);
            c.send(link, epoch, now)?;
        }
        Ok(())
    }
}
pub fn client(id: SessionId, mut link: AudioLink, controls: Controls) -> ResultOf<Worker> {
    spawn(id, move |stop| {
        let origin = Instant::now();
        let sid = hex::encode(id.0);
        let mut epoch = 0;
        let mut speaker: Option<Playback> = None;
        let mut input: Option<Microphone> = None;
        let mut rx: Option<Playout> = None;
        let mut last = None;
        let mut telemetry = Instant::now();
        let mut rejected = false;
        let mut route = wd_audio::route_generation();
        while !stop.load(Ordering::Acquire) {
            let now = origin.elapsed().as_micros() as u64;
            let opts = controls.settings.lock().map_err(error)?.clone();
            let talk = opts.talking() && wd_audio::FOCUS.load(Ordering::Acquire);
            let next_route = wd_audio::route_generation();
            if next_route != route {
                route = next_route;
                if talk {
                    last = None;
                }
            }
            let mode = (opts.profile.clone(), opts.listen, talk);
            if last.as_ref() != Some(&mode) {
                epoch += 1;
                rejected = false;
                input = None;
                if !opts.listen
                    || last
                        .as_ref()
                        .is_some_and(|(p, _, _): &(AudioProfile, bool, bool)| p != &opts.profile)
                {
                    rx = None;
                    speaker = None;
                }
                link.send(&Sound::Configure {
                    epoch,
                    profile: opts.profile.clone(),
                    listen: opts.listen,
                    mic: talk,
                })
                .map_err(error)?;
                last = Some(mode);
            }
            for _ in 0..32 {
                let Some(msg) = link.poll().map_err(error)? else {
                    break;
                };
                match msg {
                    Sound::State {
                        epoch: e,
                        listen,
                        mic,
                        reason,
                    } if epoch == e => {
                        if !reason.is_empty() {
                            emit(json!({"session":sid,"audio_error":reason}))
                        }
                        if listen && opts.listen {
                            if speaker.is_none() {
                                speaker = Some(
                                    wd_audio::playback(id, opts.profile.channels).map_err(error)?,
                                );
                                rx = Some(Playout::new(opts.profile.clone()).map_err(error)?);
                            }
                        } else {
                            rx = None;
                            speaker = None;
                        }
                        if mic && talk && !rejected {
                            if input.is_none() {
                                match Microphone::open(&opts.profile) {
                                    Ok(device) => input = Some(device),
                                    Err(err) => {
                                        emit(json!({"session":sid,"audio_error":err}));
                                        rejected = true;
                                    }
                                }
                            }
                        } else {
                            input = None
                        }
                        emit(
                            json!({"session":sid,"sound":{"listen":speaker.is_some(),"mic":input.is_some()}}),
                        );
                    }
                    Sound::Frame(e, p) if epoch == e => {
                        if let Some(b) = rx.as_mut() {
                            b.push(p, now)
                        }
                    }
                    _ => {}
                }
            }
            if let (Some(b), Some(s)) = (&mut rx, &mut speaker) {
                s.level(if opts.muted { 0. } else { opts.volume });
                // Catch up after a scheduling delay without sleeping between
                // overdue quanta. Bound the work so microphone/PTT stay live.
                let video = controls.clock();
                let device = wd_audio::DEVICE_US.load(Ordering::Relaxed);
                for _ in 0..4 {
                    let Some(pcm) = b.pull(now, video, device) else {
                        break;
                    };
                    if let Err(e) = s.write(pcm) {
                        emit(json!({"session":sid,"audio_error":error(e)}));
                        rejected = true;
                        controls.settings.lock().map_err(error)?.listen = false;
                        break;
                    }
                }
                if telemetry.elapsed() >= Duration::from_millis(250) {
                    emit(json!({"session":sid,"audio_metrics":b.metrics()}));
                    telemetry = Instant::now();
                }
            }
            if let Some(m) = &mut input {
                if let Err(err) = m.tick(&mut link, epoch, now) {
                    emit(json!({"session":sid,"audio_error":err}));
                    rejected = true;
                }
            }
            if rejected {
                input = None;
                let mut s = controls.settings.lock().map_err(error)?;
                s.microphone = false;
                s.pressed = false;
                rejected = false;
            }
            thread::sleep(Duration::from_micros(750));
        }
        Ok(())
    })
}

#[cfg(any(windows, target_os = "linux"))]
static TRANSFER: AtomicU64 = AtomicU64::new(0);
#[cfg(any(windows, target_os = "linux"))]
pub fn moved() {
    TRANSFER.fetch_add(1, Ordering::AcqRel);
}

#[cfg(target_os = "android")]
pub fn serve(_: SessionId, _: AudioLink, _: Target, _: Instant) -> ResultOf<Worker> {
    Err("Client only".into())
}

#[cfg(any(windows, target_os = "linux"))]
mod desktop {
    use super::*;
    use wd_session::AudioState;
    #[cfg(windows)]
    type Lease = Arc<wd_audio::Cable>;
    #[cfg(target_os = "linux")]
    type Lease = wd_audio::VirtualMic;

    struct Forward {
        out: Device,
        queue: Playout,
        _lease: Option<Lease>,
        last: Option<Instant>,
    }
    impl Forward {
        fn open(id: SessionId, target: &Target, p: &AudioProfile) -> ResultOf<Self> {
            #[cfg(windows)]
            let (port, lease) = {
                let _ = id;
                let cable = if let Target::Workspace(w) = target {
                    seats::WS.lock().map_err(error)?.audio(*w).map_err(error)?
                } else {
                    Arc::new(wd_audio::Cable::reserve().map_err(error)?)
                };
                (cable.inject(), Some(cable))
            };
            #[cfg(target_os = "linux")]
            let (port, lease) = if let Target::Workspace(w) = target {
                (
                    Port::Guest(
                        seats::WS.lock().map_err(error)?.audio(*w).map_err(error)?,
                        true,
                    ),
                    None,
                )
            } else {
                let v = wd_audio::VirtualMic::create(&hex::encode(id.0)).map_err(error)?;
                (v.inject(), Some(v))
            };
            Ok(Self {
                out: Device::open(port, 1).map_err(error)?,
                queue: Playout::new(p.voice()).map_err(error)?,
                _lease: lease,
                last: None,
            })
        }
    }
    fn open(
        target: &Target,
        p: &AudioProfile,
        owner: Option<&wd_audio::WindowWatch>,
    ) -> ResultOf<Capture> {
        let port = match target {
            Target::Physical(_) => Port::System,
            Target::Window(_) | Target::Game(_) => {
                Port::Process(owner.ok_or("Window owner unavailable")?.pid)
            }
            Target::VirtualDisplay(display) => Port::Process(seats::transferred(*display)?),
            Target::Workspace(id) => {
                let bus = seats::WS.lock().map_err(error)?.audio(*id).map_err(error)?;
                #[cfg(windows)]
                {
                    let mut capture = Capture::new(bus.capture(), p)?;
                    capture.lease = Some(bus);
                    return Ok(capture);
                }
                #[cfg(target_os = "linux")]
                {
                    Port::Guest(bus, false)
                }
            }
        };
        Capture::new(port, p)
    }
    fn set(id: SessionId, listen: bool, mic: bool) -> ResultOf<()> {
        host(|h| h.set_audio(id, listen, mic).map_err(error))?;
        changed();
        Ok(())
    }
    pub fn serve(
        id: SessionId,
        mut link: AudioLink,
        target: Target,
        origin: Instant,
    ) -> ResultOf<Worker> {
        let grants = host(|h| Ok(h.current(id).map_err(error)?.scope.permissions.clone()))?;
        spawn(id, move |stop| {
            let mut epoch = 0;
            let mut owner = match target {
                Target::Window(hwnd) | Target::Game(hwnd) if grants.audio => {
                    wd_audio::WindowWatch::open(hwnd).ok()
                }
                _ => None,
            };
            let mut profile = AudioProfile::default();
            let (mut requested, mut voice) = (false, false);
            let mut capture: Option<Capture> = None;
            let mut forward: Option<Forward> = None;
            let mut applied = None;
            let mut last_revision = 0;
            let mut retry = Instant::now();
            let mut check_bus = Instant::now();
            #[cfg(windows)]
            let mut mute = None;
            let mut rate = (Instant::now(), 0);
            let mut run = || -> ResultOf<()> {
                while !stop.load(Ordering::Acquire) {
                    let now = origin.elapsed().as_micros() as u64;
                    let AudioState {
                        mic_blocked,
                        audio_blocked,
                        local_mute,
                        ..
                    } = host(|h| h.audio_state(id).map_err(error))?;
                    let revision = if matches!(target, Target::VirtualDisplay(_)) {
                        TRANSFER.load(Ordering::Acquire)
                    } else {
                        0
                    };
                    if revision != last_revision {
                        last_revision = revision;
                        capture = None;
                        applied = None;
                    }
                    if let Target::Workspace(w) = target {
                        if check_bus.elapsed() >= Duration::from_millis(100)
                            && (capture.is_some() || forward.is_some())
                        {
                            seats::WS.lock().map_err(error)?.audio(w).map_err(error)?;
                            check_bus = Instant::now();
                        }
                    }
                    if owner.as_mut().is_some_and(|window| !window.live()) {
                        return Err("Audio window closed".into());
                    }
                    if let Target::VirtualDisplay(display) = target {
                        if capture.is_some() && check_bus.elapsed() >= Duration::from_millis(250) {
                            if seats::transferred(display).is_err() {
                                capture = None;
                                applied = None;
                            }
                            check_bus = Instant::now();
                        }
                    }
                    let mut reason = String::new();
                    for _ in 0..32 {
                        let Some(message) = link.poll().map_err(error)? else {
                            break;
                        };
                        match message {
                            Sound::Configure {
                                epoch: e,
                                profile: p,
                                listen,
                                mic,
                            } if e > epoch => {
                                p.validate().map_err(error)?;
                                if p.channels == 1 {
                                    return Err("Invalid speaker layout".into());
                                }
                                if rate.0.elapsed() > Duration::from_secs(1) {
                                    rate = (Instant::now(), 0)
                                }
                                rate.1 += 1;
                                if rate.1 > 32 {
                                    return Err("Audio configuration rate exceeded".into());
                                }
                                epoch = e;
                                requested = listen && grants.audio;
                                voice = mic && grants.microphone;
                                if profile != p {
                                    capture = None;
                                }
                                // A new mic encoder starts at sequence zero.
                                // Never retain PCM or PLC state across epochs.
                                forward = None;
                                profile = p;
                                applied = None;
                            }
                            Sound::Frame(e, p) if e == epoch && !mic_blocked && voice => {
                                if let Some(f) = &mut forward {
                                    if f.last.is_none() {
                                        let granted = host(|h| {
                                            match h.set_audio(id, capture.is_some(), true) {
                                                Ok(()) => Ok(true),
                                                Err(wd_session::Error::Unavailable) => Ok(false),
                                                Err(e) => Err(error(e)),
                                            }
                                        })?;
                                        if !granted {
                                            voice = false;
                                            applied = None;
                                            reason = "Workspace microphone already in use".into();
                                            continue;
                                        }
                                        changed();
                                    }
                                    f.last = Some(Instant::now());
                                    f.queue.push(p, now);
                                }
                            }
                            _ => {}
                        }
                    }
                    let policy = (audio_blocked, mic_blocked, local_mute, revision);
                    // A Linux game may not create its first audio stream until
                    // well after the user opened the window.
                    let retry_pid = cfg!(target_os = "linux")
                        && requested
                        && !audio_blocked
                        && matches!(
                            target,
                            Target::Game(_) | Target::Window(_) | Target::VirtualDisplay(_)
                        )
                        && capture.is_none()
                        && retry.elapsed() >= Duration::from_secs(1);
                    if applied != Some(policy) || retry_pid {
                        if !requested || audio_blocked {
                            capture = None
                        } else if capture.is_none() {
                            retry = Instant::now();
                            match open(&target, &profile, owner.as_ref()) {
                                Ok(c) => capture = Some(c),
                                Err(e) if !retry_pid => reason = e,
                                Err(_) => {}
                            }
                        }
                        if !voice || mic_blocked {
                            forward = None
                        } else if forward.is_none() {
                            match Forward::open(id, &target, &profile) {
                                Ok(f) => forward = Some(f),
                                Err(e) => reason = e,
                            }
                        }
                        #[cfg(windows)]
                        if local_mute && capture.is_some() && mute.is_none() {
                            match wd_audio::LocalMute::acquire() {
                                Ok(m) => mute = Some(m),
                                Err(e) => reason = error(e),
                            }
                        } else if !local_mute || capture.is_none() {
                            mute = None
                        }
                        if stop.load(Ordering::Acquire) {
                            break;
                        }
                        set(
                            id,
                            capture.is_some(),
                            forward.as_ref().is_some_and(|m| m.last.is_some()),
                        )?;
                        link.send(&Sound::State {
                            epoch,
                            listen: capture.is_some(),
                            mic: forward.is_some(),
                            reason,
                        })
                        .map_err(error)?;
                        applied = Some(policy);
                    }
                    if let Some(c) = &mut capture {
                        if let Err(e) = c.device.tick() {
                            if cfg!(target_os = "linux")
                                && matches!(
                                    target,
                                    Target::Game(_) | Target::Window(_) | Target::VirtualDisplay(_)
                                )
                            {
                                capture = None;
                                applied = None;
                                continue;
                            }
                            return Err(error(e));
                        }
                        // A single WASAPI loopback period can contain several
                        // Opus packets. Recheck permissions before each send.
                        for _ in 0..4 {
                            let available = c.device.input.slots();
                            if available < c.pcm.len() {
                                break;
                            }
                            let pending_us =
                                available as u64 * 1000 / (48 * profile.channels as u64);
                            let capture_time =
                                (origin.elapsed().as_micros() as u64).saturating_sub(pending_us);
                            let _ = c.device.input.pop_partial_slice(&mut c.pcm);
                            if host(|h| Ok(h.audio_state(id).map_err(error)?.listening))?
                                && (!matches!(target, Target::VirtualDisplay(_))
                                    || TRANSFER.load(Ordering::Acquire) == revision)
                                && !stop.load(Ordering::Acquire)
                            {
                                c.send(&mut link, epoch, capture_time)?;
                            }
                        }
                    }
                    if let Some(f) = &mut forward {
                        if f.last
                            .is_some_and(|t| t.elapsed() > Duration::from_millis(350))
                        {
                            f.last = None;
                            set(id, capture.is_some(), false)?;
                        }
                        if let Some(samples) = f.queue.pull(now, None, 0) {
                            if f.last.is_some()
                                && host(|h| Ok(h.audio_state(id).map_err(error)?.microphone))?
                            {
                                let _ = f.out.output.push_partial_slice(samples);
                            }
                        }
                        f.out.tick().map_err(error)?;
                    }
                    thread::sleep(Duration::from_micros(750));
                }
                Ok(())
            };
            let result = run();
            if !stop.load(Ordering::Acquire) {
                let _ = set(id, false, false);
                let _ = link.send(&Sound::State {
                    epoch,
                    listen: false,
                    mic: false,
                    reason: "Audio stopped".into(),
                });
            }
            result
        })
    }
}
#[cfg(any(windows, target_os = "linux"))]
pub use desktop::serve;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ptt_requires_active_grant() {
        let mut s = Settings {
            microphone: true,
            ..Default::default()
        };
        assert!(s.validate(&Permissions::default()).is_err());
        assert!(!s.talking());
        s.pressed = true;
        assert!(s.talking());
        s.active = false;
        assert!(!s.talking());
    }
}
