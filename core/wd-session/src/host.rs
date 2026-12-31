use super::*;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, net::IpAddr};
use wd_audit::{Event, LocalJournal, Record};
use wd_crypto::{random, HostPin, Keys};
use wd_input::{Couch, CouchSlots, GamepadBackend, Input, InputGuard, Slot};
use wd_protocol::{Fingerprint, Signal, Spectator, Target};
use Error::*;

fn verifier(id: InviteId) -> [u8; 32] {
    Sha256::digest(id.0).into()
}
pub struct Invites {
    host: DeviceId,
    issued: std::collections::HashSet<[u8; 32]>,
    unused: HashMap<[u8; 32], (Scope, u64, Instant)>,
}
impl Invites {
    pub fn new(host: DeviceId) -> Self {
        Self {
            host,
            issued: Default::default(),
            unused: HashMap::new(),
        }
    }
    pub fn link(&mut self, scope: Scope, ttl: Duration) -> Result<InviteId, Error> {
        let id = InviteId(random());
        let expiry = now_ms()
            .checked_add(ttl.as_millis().try_into().map_err(|_| Expired)?)
            .ok_or(Expired)?;
        self.issue(OneTimeInvite {
            id,
            scope,
            expires_unix_ms: expiry,
        })?;
        Ok(id)
    }
}
impl Invitations for Invites {
    fn issue(&mut self, i: OneTimeInvite) -> Result<(), Error> {
        let now = now_ms();
        if i.expires_unix_ms <= now {
            return Err(Expired);
        }
        if matches!(i.scope.target, Target::Physical(_)) {
            return Err(Unauthorized);
        }
        let deadline = Instant::now()
            .checked_add(Duration::from_millis(i.expires_unix_ms - now))
            .ok_or(Expired)?;
        let key = verifier(i.id);
        if !self.issued.insert(key) {
            return Err(AlreadyUsed);
        }
        self.unused
            .insert(key, (i.scope, i.expires_unix_ms, deadline));
        Ok(())
    }
    fn redeem(&mut self, id: InviteId, client: DeviceId) -> Result<Session, Error> {
        let (scope, end, deadline) = self.unused.remove(&verifier(id)).ok_or(AlreadyUsed)?;
        if end <= now_ms() || Instant::now() >= deadline {
            return Err(Expired);
        }
        Ok(Session {
            id: SessionId(random()),
            host: self.host,
            client,
            tier: Tier::GuestById,
            scope,
            expires_unix_ms: Some(end),
            slot: None,
        })
    }
    fn revoke(&mut self, id: InviteId) {
        self.unused.remove(&verifier(id));
    }
}
#[derive(Clone, serde::Serialize)]
pub struct Indicator {
    pub session: Session,
    pub fingerprint: Fingerprint,
    pub controlling: bool,
    pub suspended: bool,
    pub microphone: bool,
    pub listening: bool,
    pub mic_blocked: bool,
    pub audio_blocked: bool,
    pub local_mute: bool,
}
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct AudioState {
    pub listening: bool,
    pub microphone: bool,
    pub mic_blocked: bool,
    pub audio_blocked: bool,
    pub local_mute: bool,
}
struct Live {
    // Dropping the owner wakes the transport even during a blocked send.
    lifetime: tokio::sync::watch::Sender<()>,
    sound: AudioState,
    session: Session,
    fp: Fingerprint,
    invite: Option<[u8; 32]>,
    deadline: Option<Instant>,
    resume_until: Option<Instant>,
    controlling: bool,
    injector: Option<Box<dyn InputGuard + Send>>,
    text: Vec<u8>,
    image: Vec<u8>,
    last_usage: Option<Permissions>,
    motion: wd_input::Motion,
    gamepad: wd_input::GamepadState,
}
impl Live {
    fn expired(&self, now: Instant, ms: u64) -> bool {
        self.deadline.is_some_and(|t| t <= now)
            || self.session.expires_unix_ms.is_some_and(|t| t <= ms)
            || self.resume_until.is_some_and(|t| t <= now)
    }
    fn record(&self, event: Event) -> Record {
        Record {
            at_unix_ms: now_ms(),
            session: self.session.id,
            peer: self.session.client,
            fingerprint: self.fp,
            workspace: match self.session.scope.target {
                Target::Workspace(w) => Some(w),
                _ => None,
            },
            event,
        }
    }
}
/// All mutations run under a single host lock. No category or scope comes from the network.
pub struct Host<B, J> {
    id: DeviceId,
    pin: HostPin,
    peers: HashMap<DeviceId, (Fingerprint, Tier, Scope)>,
    guest: Option<Scope>,
    invitations: Invites,
    links: HashMap<SessionId, Live>,
    pads: Couch<B>,
    journal: J,
    failed: bool,
    pending: Option<Admission>,
}
type Admission = (SessionId, Fingerprint, Option<[u8; 32]>, Option<Instant>);
pub enum Credential<'a> {
    Pin(&'a [u8]),
    Invite(InviteId),
    Paired,
}
impl<B: GamepadBackend, J: LocalJournal> Host<B, J> {
    pub fn new(id: DeviceId, pin: HostPin, backend: B, journal: J) -> Self {
        Self {
            id,
            pin,
            peers: HashMap::new(),
            guest: None,
            invitations: Invites::new(id),
            links: HashMap::new(),
            pads: Couch::new(backend),
            journal,
            failed: false,
            pending: None,
        }
    }
    pub fn verify_journal(&mut self, head: [u8; 32]) -> std::io::Result<()> {
        self.journal.verify(head).inspect_err(|_| {
            self.failed = true;
            self.stop_all();
        })
    }
    pub fn journal(&self) -> &J {
        &self.journal
    }
    pub fn allow(&mut self, peer: DeviceId, fp: Fingerprint, tier: Tier, scope: Scope) {
        self.remove(peer);
        self.peers.insert(peer, (fp, tier, scope));
    }
    pub fn remove(&mut self, peer: DeviceId) {
        self.peers.remove(&peer);
        let ids: Vec<_> = self
            .links
            .iter()
            .filter(|(_, l)| l.session.client == peer)
            .map(|(&id, _)| id)
            .collect();
        for id in ids {
            self.terminate(id)
        }
    }
    pub fn allow_pin(&mut self, scope: Option<Scope>) -> Result<(), Error> {
        if scope
            .as_ref()
            .is_some_and(|s| matches!(s.target, Target::Physical(_)))
        {
            return Err(Unauthorized);
        }
        if self.guest != scope {
            // A PIN grant is bound to the old scope, including during grace.
            // One-time invitations have an independent revocation handle.
            let ids: Vec<_> = self
                .links
                .iter()
                .filter(|(_, l)| l.session.tier == Tier::GuestById && l.invite.is_none())
                .map(|(&id, _)| id)
                .collect();
            for id in ids {
                self.terminate(id)
            }
            self.guest = scope;
        }
        Ok(())
    }
    pub fn invite(&mut self, scope: Scope, ttl: Duration) -> Result<InviteId, Error> {
        self.invitations.link(scope, ttl)
    }
    pub fn revoke(&mut self, invite: InviteId) {
        self.invitations.revoke(invite);
        let ids: Vec<_> = self
            .links
            .iter()
            .filter(|(_, l)| l.invite == Some(verifier(invite)))
            .map(|(&id, _)| id)
            .collect();
        for id in ids {
            self.terminate(id)
        }
    }
    pub fn accept(
        &mut self,
        keys: &Keys,
        ip: IpAddr,
        credential: Credential<'_>,
    ) -> Result<SessionId, Error> {
        if self.failed {
            return Err(Unavailable);
        }
        let client = keys.peer();
        let fp = keys.fingerprint();
        let mut invite = None;
        let mut deadline = None;
        let s = match credential {
            Credential::Invite(id) => {
                invite = Some(verifier(id));
                deadline = self.invitations.unused.get(&verifier(id)).map(|v| v.2);
                self.invitations.redeem(id, client)?
            }
            other => {
                let (tier, scope) = match other {
                    Credential::Pin(pin) => {
                        let grant = self.guest.clone().ok_or(Unauthorized)?;
                        self.pin.verify(ip, client, pin).map_err(|_| Unauthorized)?;
                        (Tier::GuestById, grant)
                    }
                    Credential::Paired => {
                        let (key, tier, scope) = self.peers.get(&client).ok_or(Unauthorized)?;
                        if *key != fp || *tier == Tier::GuestById {
                            return Err(Unauthorized);
                        }
                        (*tier, scope.clone())
                    }
                    Credential::Invite(_) => return Err(Unauthorized),
                };
                Session {
                    id: SessionId(random()),
                    host: self.id,
                    client,
                    tier,
                    scope,
                    expires_unix_ms: None,
                    slot: None,
                }
            }
        };
        let id = s.id;
        self.pending = Some((id, fp, invite, deadline));
        self.start(s)?;
        Ok(id)
    }
    /// Local one-shot approval for this authenticated socket only. Keep the
    /// paired grant independent, even when it points at a different screen.
    pub fn accept_station(&mut self, keys: &Keys, scope: Scope) -> Result<SessionId, Error> {
        if self.links.values().any(|l| l.session.client == keys.peer()) {
            return Err(Unavailable);
        }
        let id = SessionId(random());
        self.pending = Some((id, keys.fingerprint(), None, None));
        self.start(Session {
            id,
            host: self.id,
            client: keys.peer(),
            tier: Tier::OwnDevice,
            scope,
            expires_unix_ms: None,
            slot: None,
        })?;
        Ok(id)
    }
    /// The video loop only needs the active link's current input state.
    pub fn frame_state(&self, id: SessionId) -> Result<(bool, Option<Slot>), Error> {
        let session = self.current(id)?;
        Ok((self.links[&id].controlling, session.slot))
    }
    pub fn indicators(&self) -> Vec<Indicator> {
        self.links
            .values()
            .map(|l| Indicator {
                session: l.session.clone(),
                fingerprint: l.fp,
                controlling: l.controlling,
                suspended: l.resume_until.is_some(),
                microphone: l.sound.microphone,
                listening: l.sound.listening,
                mic_blocked: l.sound.mic_blocked,
                audio_blocked: l.sound.audio_blocked,
                local_mute: l.sound.local_mute,
            })
            .collect()
    }
    pub fn session_count(&self) -> usize {
        self.links.len()
    }
    pub fn lifetime(&self, id: SessionId) -> Result<tokio::sync::watch::Receiver<()>, Error> {
        self.current(id)?;
        Ok(self.links[&id].lifetime.subscribe())
    }
    pub fn audio_state(&self, id: SessionId) -> Result<AudioState, Error> {
        self.current(id)?;
        Ok(self.links[&id].sound)
    }
    pub fn audio_policy(
        &mut self,
        id: SessionId,
        audio_blocked: bool,
        mic_blocked: bool,
        local_mute: bool,
    ) -> Result<(), Error> {
        let target = &self.current(id)?.scope.target;
        if local_mute && !matches!(target, Target::Physical(_)) {
            return Err(Unauthorized);
        }
        let state = self.links[&id].sound;
        self.set_audio(
            id,
            state.listening && !audio_blocked,
            state.microphone && !mic_blocked,
        )?;
        let sound = &mut self.links.get_mut(&id).ok_or(Unauthorized)?.sound;
        sound.mic_blocked = mic_blocked;
        sound.audio_blocked = audio_blocked;
        sound.local_mute = local_mute;
        Ok(())
    }
    /// Grants alone never light an indicator. The endpoint must be ready,
    /// and the activation must be durably journaled before accepting PCM.
    pub fn set_audio(&mut self, id: SessionId, listen: bool, mic: bool) -> Result<(), Error> {
        let scope = &self.current(id)?.scope;
        let old = self.links[&id].sound;
        if (listen && (!scope.permissions.audio || old.audio_blocked))
            || (mic && (!scope.permissions.microphone || old.mic_blocked))
        {
            return Err(Unauthorized);
        }
        if mic
            && matches!(scope.target, Target::Workspace(_))
            && self.links.iter().any(|(key, l)| {
                *key != id && l.sound.microphone && l.session.scope.target == scope.target
            })
        {
            return Err(Unavailable);
        }
        if old.microphone != mic {
            self.audit(id, Event::Microphone(mic))?
        }
        if old.listening != listen {
            self.audit(id, Event::Listening(listen))?
        }
        let sound = &mut self.links.get_mut(&id).ok_or(Unauthorized)?.sound;
        sound.listening = listen;
        sound.microphone = mic;
        Ok(())
    }
    pub fn current(&self, id: SessionId) -> Result<&Session, Error> {
        let l = self.links.get(&id).ok_or(Unauthorized)?;
        if self.failed || l.resume_until.is_some() || l.expired(Instant::now(), now_ms()) {
            return Err(Expired);
        }
        Ok(&l.session)
    }
    pub fn audit(&mut self, id: SessionId, event: Event) -> Result<(), Error> {
        self.current(id)?;
        let r = self.links[&id].record(event);
        if self.journal.append(r).is_err() {
            self.failed = true;
            self.stop_all();
            return Err(Unavailable);
        }
        Ok(())
    }
    pub fn bind(&mut self, id: SessionId, sink: Box<dyn InputGuard + Send>) -> Result<(), Error> {
        self.current(id)?;
        let l = self.links.get_mut(&id).ok_or(Unauthorized)?;
        if let Some(old) = l.injector.as_mut() {
            old.reset()
        }
        l.injector = Some(sink);
        Ok(())
    }
    fn neutral(&mut self, id: SessionId) {
        if let Some(l) = self.links.get_mut(&id) {
            l.gamepad = Default::default();
            l.motion.reset_tracking();
            if let Some(i) = l.injector.as_mut() {
                i.reset()
            }
            if l.session.slot.is_some()
                && self
                    .pads
                    .report(l.session.client, &Default::default())
                    .is_err()
            {
                self.pads.release(l.session.client);
                l.session.slot = None;
            }
        }
    }
    /// One keyboard/mouse authority per OS target. Gamepad-only participants
    /// retain their own slots when keyboard control moves to another viewer.
    pub fn control(&mut self, id: SessionId, on: bool) -> Result<(), Error> {
        let session = self.current(id)?.clone();
        if self.links[&id].controlling == on {
            return Ok(());
        }
        if on {
            if session.scope.permissions.gamepad && session.slot.is_none() {
                if matches!(session.scope.target, Target::Workspace(_)) {
                    return Err(Unauthorized);
                }
                let slot = self.pads.auto(session.client).map_err(|_| Unavailable)?;
                self.links.get_mut(&id).ok_or(Unauthorized)?.session.slot = Some(slot);
            }
            let previous: Vec<_> = self
                .links
                .iter()
                .filter(|(other, l)| {
                    **other != id
                        && l.controlling
                        && shared_controls(&session.scope, &l.session.scope)
                })
                .map(|(id, _)| *id)
                .collect();
            for previous in previous {
                self.disable_control(previous)?;
            }
            self.audit(id, Event::Control(true))?;
            self.links.get_mut(&id).ok_or(Unauthorized)?.controlling = true;
            Ok(())
        } else {
            self.disable_control(id)
        }
    }
    fn disable_control(&mut self, id: SessionId) -> Result<(), Error> {
        self.neutral(id);
        let l = self.links.get_mut(&id).ok_or(Unauthorized)?;
        if l.session.slot.take().is_some() {
            self.pads.release(l.session.client)
        }
        l.controlling = false;
        l.last_usage = None;
        l.text.clear();
        l.image.clear();
        if self.current(id).is_ok() {
            self.audit(id, Event::Control(false))?;
        }
        Ok(())
    }
    pub fn swap_gamepad_slots(&mut self, a: Slot, b: Slot) -> Result<(), Error> {
        let result = self.pads.swap(a, b);
        if matches!(result, Err(wd_input::Error::Denied)) {
            return Err(Unauthorized);
        }
        // A gyro-only update merges with the last full report. Never replay
        // pre-swap buttons or axes, even when only one device acknowledged reset.
        for l in self
            .links
            .values_mut()
            .filter(|l| l.session.slot.is_some_and(|s| s == a || s == b))
        {
            l.gamepad = Default::default();
            l.motion.reset_tracking();
            l.session.slot = self.pads.slot(l.session.client);
        }
        result.map_err(|_| Unavailable)
    }
    pub fn observe(&mut self, id: SessionId, s: &Spectator) -> Result<(), Error> {
        let p = &self.current(id)?.scope.permissions;
        let xy = |x: &f32, y: &f32| (0.0..=1.).contains(x) && (0.0..=1.).contains(y);
        let mut used = Permissions::default();
        match s {
            Spectator::Pointer { x, y } if p.pointer && xy(x, y) => used.pointer = true,
            Spectator::Mark { x, y, ttl_ms }
                if p.annotate && xy(x, y) && (1..=10000).contains(ttl_ms) =>
            {
                used.annotate = true
            }
            Spectator::RequestControl if p.request_control => used.request_control = true,
            _ => return Err(Unauthorized),
        }
        let live = self.links.get_mut(&id).ok_or(Unauthorized)?;
        if live.last_usage.as_ref() == Some(&used) {
            return Ok(());
        }
        live.last_usage = Some(used.clone());
        self.audit(id, Event::Used(used))
    }
    pub fn input(&mut self, id: SessionId, event: Input) -> Result<(), Error> {
        let s = self.current(id)?.clone();
        let l = self.links.get_mut(&id).ok_or(Unauthorized)?;
        if !l.controlling {
            return Err(Unauthorized);
        }
        let p = &s.scope.permissions;
        let mut used = Permissions::default();
        let event = match event {
            Input::Calibrate(samples) if p.gyro && samples.len() <= 256 => {
                return l.motion.calibrate(&samples).map_err(|_| Unauthorized)
            }
            Input::Sensors {
                rates,
                accel,
                dt,
                profile,
            } if p.gyro => {
                used.gyro = true;
                l.motion
                    .process(rates, accel, dt, &profile)
                    .map_err(|_| Unauthorized)?
            }
            Input::Calibrate(_) | Input::Sensors { .. } => return Err(Unauthorized),
            other => other,
        };
        match event {
            Input::Gyro {
                axes,
                target: wd_protocol::GyroTarget::DualShock4,
            } if p.gyro
                && p.gamepad
                && s.slot.is_some()
                && axes.iter().all(|v| v.abs() <= 200.) =>
            {
                let state = wd_input::GamepadState {
                    motion: axes,
                    ..l.gamepad.clone()
                };
                self.pads
                    .report(s.client, &state)
                    .map_err(|_| Unavailable)?;
                l.gamepad = state;
                used.gyro = true;
                used.gamepad = true;
            }
            Input::Pad(_, state)
                if s.slot.is_some() && p.gamepad && (state.motion == [0.; 3] || p.gyro) =>
            {
                self.pads
                    .report(s.client, &state)
                    .map_err(|_| Unavailable)?;
                used.gamepad = true;
                used.gyro = state.motion != [0.; 3];
                l.gamepad = state;
            }
            Input::Pad(..) => return Err(Unauthorized),
            other => {
                match &other {
                    Input::Key { .. } | Input::DesktopText(_) => used.keyboard = true,
                    Input::Mouse { .. } | Input::DesktopPointer { .. } | Input::Wheel(_) => {
                        used.mouse = true
                    }
                    Input::Pen { .. } | Input::Stylus(_) => used.stylus = true,
                    _ => used.gyro = true,
                }
                l.injector
                    .as_mut()
                    .ok_or(Unavailable)?
                    .inject_checked(s.tier, &s.scope.target, p, other)
                    .map_err(|_| Unauthorized)?;
            }
        }
        let live = self.links.get_mut(&id).ok_or(Unauthorized)?;
        if live.last_usage.as_ref() == Some(&used) {
            return Ok(());
        }
        live.last_usage = Some(used.clone());
        self.audit(id, Event::Used(used))
    }
    pub fn permit_upload(&self, id: SessionId, upload: &Upload) -> Result<(), Error> {
        let p = &self.current(id)?.scope.permissions;
        if !self.links[&id].controlling || !transfer_allowed(p, upload.kind()) {
            return Err(Unauthorized);
        }
        if let Upload::File { name, .. } = upload {
            validate_filename(name)?
        }
        Ok(())
    }
    /// The only clipboard storage accessible to peers belongs to this live session.
    pub fn clipboard(
        &mut self,
        id: SessionId,
        image: bool,
        write: Option<Vec<u8>>,
    ) -> Result<Vec<u8>, Error> {
        self.clipboard_data(id, image, write).map(<[u8]>::to_vec)
    }
    /// Receiving an upload only needs to move its allocation into the session.
    pub fn store_clipboard(
        &mut self,
        id: SessionId,
        image: bool,
        bytes: Vec<u8>,
    ) -> Result<(), Error> {
        self.clipboard_data(id, image, Some(bytes)).map(|_| ())
    }
    fn clipboard_data(
        &mut self,
        id: SessionId,
        image: bool,
        write: Option<Vec<u8>>,
    ) -> Result<&[u8], Error> {
        let p = &self.current(id)?.scope.permissions;
        if !self.links[&id].controlling
            || !transfer_allowed(
                p,
                if image {
                    Transfer::Image
                } else {
                    Transfer::Text
                },
            )
        {
            return Err(Unauthorized);
        }
        if let Some(bytes) = &write {
            if bytes.len() > 8 * 1024 * 1024
                || (image && !bytes.starts_with(b"\x89PNG\r\n\x1a\n"))
                || (!image && std::str::from_utf8(bytes).is_err())
            {
                return Err(Unauthorized);
            }
        }
        self.audit(
            id,
            Event::Used(Permissions {
                clipboard_text: !image,
                clipboard_images: image,
                ..Default::default()
            }),
        )?;
        let l = self.links.get_mut(&id).ok_or(Unauthorized)?;
        let slot = if image { &mut l.image } else { &mut l.text };
        if let Some(bytes) = write {
            *slot = bytes
        }
        Ok(slot)
    }
    pub fn file(
        &mut self,
        id: SessionId,
        dir: &std::path::Path,
        name: &str,
        data: &[u8],
        drag: bool,
    ) -> Result<(), Error> {
        use std::io::Write;
        let p = &self.current(id)?.scope.permissions;
        if !self.links[&id].controlling
            || !transfer_allowed(
                p,
                if drag {
                    Transfer::DragDrop
                } else {
                    Transfer::File
                },
            )
            || data.len() > 64 * 1024 * 1024
        {
            return Err(Unauthorized);
        }
        validate_filename(name)?;
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(dir.join(name))
            .map_err(|_| Unavailable)?;
        f.write_all(data)
            .and_then(|_| f.sync_data())
            .map_err(|_| Unavailable)?;
        self.audit(
            id,
            Event::File {
                name: name.into(),
                bytes: data.len() as u64,
            },
        )
    }
    /// Only a live controlling owner can use a preconfigured LAN relay.
    pub fn wake_saved(&mut self, id: SessionId, permitted: Option<[u8; 6]>) -> Result<(), Error> {
        let session = self.current(id)?;
        if session.tier != Tier::OwnDevice
            || !matches!(session.scope.target, Target::Physical(_))
            || !self.links[&id].controlling
        {
            return Err(Unauthorized);
        }
        let mac = permitted.ok_or(Unauthorized)?;
        self.wake(id, Signal::Wake(mac), mac)
    }

    pub fn wake(&mut self, id: SessionId, signal: Signal, permitted: [u8; 6]) -> Result<(), Error> {
        if !self.current(id)?.scope.permissions.wake || signal != Signal::Wake(permitted) {
            return Err(Unauthorized);
        }
        self.audit(
            id,
            Event::Used(Permissions {
                wake: true,
                ..Default::default()
            }),
        )?;
        wd_net::wake_lan(
            permitted,
            std::net::SocketAddrV4::new(std::net::Ipv4Addr::BROADCAST, 9),
        )
        .map_err(|_| Unavailable)
    }
    pub fn resume(&mut self, id: SessionId, keys: &Keys) -> Result<(), Error> {
        let l = self.links.get_mut(&id).ok_or(Unauthorized)?;
        if l.resume_until.is_none()
            || l.expired(Instant::now(), now_ms())
            || l.session.client != keys.peer()
            || l.fp != keys.fingerprint()
        {
            return Err(Unauthorized);
        }
        l.resume_until = None;
        self.audit(id, Event::Resumed)
    }
    pub fn stop_all(&mut self) {
        // Release all participants before the first potentially slow durable write.
        for id in self.links.keys().copied().collect::<Vec<_>>() {
            self.neutral(id);
        }
        for (_, link) in self.links.drain() {
            if link.session.slot.is_some() {
                self.pads.release(link.session.client);
            }
            if !self.failed
                && self
                    .journal
                    .append(link.record(Event::Disconnected))
                    .is_err()
            {
                self.failed = true;
            }
        }
    }
}
impl<B: GamepadBackend, J: LocalJournal> SessionManager for Host<B, J> {
    fn start(&mut self, mut s: Session) -> Result<(), Error> {
        let (id, fp, invite, deadline) = self.pending.take().ok_or(Unauthorized)?;
        if id != s.id || self.failed || self.links.contains_key(&id) {
            return Err(Unauthorized);
        }
        let p = &mut s.scope.permissions;
        if matches!(s.scope.target, Target::VirtualDisplay(_)) {
            // A tablet shortcut is distinct from full OS keyboard/mouse access.
            if s.tier != Tier::OwnDevice || !cfg!(windows) {
                p.keyboard = false;
                p.mouse = false;
            } else if p.stylus {
                p.mouse = false;
            }
        }
        if matches!(s.scope.target, Target::Physical(_))
            && (s.tier != Tier::OwnDevice || !cfg!(windows))
        {
            p.keyboard = false;
            p.mouse = false;
        }
        if matches!(s.tier, Tier::GuestById | Tier::Friend) {
            p.bypass_input_guard = false;
            p.wake = false;
            p.power = false
        }
        if s.tier == Tier::GuestById {
            p.transfer_window = false;
            if !matches!(s.scope.target, Target::Workspace(_)) {
                p.launch_app = false
            }
        }
        let live = Live {
            lifetime: tokio::sync::watch::channel(()).0,
            sound: Default::default(),
            session: s,
            fp,
            deadline,
            invite,
            controlling: false,
            resume_until: None,
            injector: None,
            text: Vec::new(),
            image: Vec::new(),
            last_usage: None,
            motion: Default::default(),
            gamepad: Default::default(),
        };
        if live.expired(Instant::now(), now_ms()) {
            return Err(Expired);
        }
        self.links.insert(id, live);
        self.audit(id, Event::Connected)
    }
    fn active(&self, device: DeviceId) -> Vec<SessionId> {
        self.links
            .iter()
            .filter(|(id, l)| {
                (l.session.client == device || l.session.host == device)
                    && self.current(**id).is_ok()
            })
            .map(|(&id, _)| id)
            .collect()
    }
    fn lost(&mut self, id: SessionId, grace: Duration) {
        if grace.is_zero() {
            self.terminate(id);
            return;
        }
        self.neutral(id);
        let _ = self.set_audio(id, false, false);
        if self.current(id).is_ok() && self.audit(id, Event::Suspended).is_err() {
            return;
        }
        if let Some(l) = self.links.get_mut(&id) {
            l.resume_until
                .get_or_insert(Instant::now() + grace.min(Duration::from_secs(300)));
        }
    }
    fn watchdog(&mut self, now: Instant, unix_ms: u64) {
        for live in self.links.values_mut() {
            if let Some(sink) = &mut live.injector {
                sink.check_focus(&live.session.scope.target);
            }
        }
        self.invitations
            .unused
            .retain(|_, (_, end, t)| *end > unix_ms && *t > now);
        let dead: Vec<_> = self
            .links
            .iter()
            .filter(|(_, l)| l.expired(now, unix_ms))
            .map(|(&id, _)| id)
            .collect();
        for id in dead {
            self.terminate(id)
        }
    }
    fn terminate(&mut self, id: SessionId) {
        self.neutral(id);
        if let Some(l) = self.links.remove(&id) {
            if l.session.slot.is_some() {
                self.pads.release(l.session.client)
            }
            let record = l.record(Event::Disconnected);
            drop(l);
            if self.journal.append(record).is_err() {
                self.failed = true;
                self.stop_all();
            }
        }
    }
}
#[test]
fn scoped_expiry_and_single_use() {
    let mut i = Invites::new(DeviceId([1; 32]));
    let client = DeviceId([2; 32]);
    let scope = Scope {
        target: Target::Window(5),
        permissions: Default::default(),
    };
    assert_eq!(
        i.issue(OneTimeInvite {
            id: InviteId([4; 32]),
            expires_unix_ms: now_ms(),
            scope: scope.clone()
        }),
        Err(Expired)
    );
    let code = i.link(scope.clone(), Duration::from_secs(60)).unwrap();
    let s = i.redeem(code, client).unwrap();
    assert_eq!(s.scope, scope);
    assert!(s.expires_unix_ms.is_some());
    assert!(matches!(i.redeem(code, client), Err(AlreadyUsed)));
    assert_eq!(
        i.issue(OneTimeInvite {
            id: code,
            expires_unix_ms: now_ms() + 60000,
            scope
        }),
        Err(AlreadyUsed)
    );
}

fn validate_filename(name: &str) -> Result<(), Error> {
    if name.is_empty()
        || name.len() > 180
        || name.starts_with('.')
        || name.ends_with('.')
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    {
        return Err(Unauthorized);
    }
    let base = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            base.strip_prefix(prefix)
                .is_some_and(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_digit())
        })
    {
        return Err(Unauthorized);
    }
    Ok(())
}
#[test]
fn rejects_aliases_and_path_components() {
    for name in [
        "..",
        "../data",
        "A:stream",
        "CON.txt",
        "nul",
        "COM9.xml",
        "Lpt1",
        "trailing.",
        "a/b",
        r"x\y",
        "",
    ] {
        assert_eq!(validate_filename(name), Err(Unauthorized));
    }
    assert!(validate_filename("sample-01.blend").is_ok());
}

fn shared_controls(first: &Scope, second: &Scope) -> bool {
    let exclusive = |p: &Permissions| p.keyboard || p.mouse || p.stylus;
    let desktop = |s: &Scope| {
        matches!(s.target, Target::Physical(_))
            || (matches!(s.target, Target::VirtualDisplay(_)) && !s.permissions.stylus)
    };
    let same = match (&first.target, &second.target) {
        // Physical and extended Windows displays use the same OS cursor.
        _ if desktop(first) && desktop(second) => true,
        (Target::Window(a), Target::Game(b)) | (Target::Game(a), Target::Window(b)) => a == b,
        (a, b) => a == b,
    };
    same && exclusive(&first.permissions) && exclusive(&second.permissions)
}
#[test]
fn same_window_or_game_needs_single_keyboard_owner() {
    let mut a = Scope {
        target: Target::Window(7),
        permissions: Permissions {
            keyboard: true,
            ..Default::default()
        },
    };
    let mut b = Scope {
        target: Target::Game(7),
        permissions: Permissions {
            mouse: true,
            ..Default::default()
        },
    };
    assert!(shared_controls(&a, &b));
    a.target = Target::Physical(1);
    b.target = Target::Physical(2);
    assert!(shared_controls(&a, &b));
    b.target = Target::VirtualDisplay(99);
    assert!(shared_controls(&a, &b));
    a.target = Target::VirtualDisplay(98);
    assert!(shared_controls(&a, &b));
    a.permissions.stylus = true;
    assert!(!shared_controls(&a, &b));
    a.permissions.stylus = false;
    a.target = Target::Window(7);
    b.target = Target::Game(8);
    assert!(!shared_controls(&a, &b));
    a.target = Target::Game(8);
    a.permissions = Permissions {
        gamepad: true,
        ..Default::default()
    };
    assert!(!shared_controls(&a, &b));
}
