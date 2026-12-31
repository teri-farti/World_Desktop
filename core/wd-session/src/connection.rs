use super::*;
use serde::{Deserialize, Serialize};
use std::io;
use wd_crypto::{Exchange, Identity, KeyStore, Keys};
use wd_net::{Channel, Link};
use wd_protocol::{decode, encode, Spectator, Target, Telemetry};
use Error::*;

const BLOCK: usize = 60 * 1024;
#[derive(Serialize, Deserialize)]
pub enum Upload {
    Clipboard { image: bool },
    File { name: String, drag: bool },
}
impl Upload {
    pub fn kind(&self) -> Transfer {
        match self {
            Self::Clipboard { image: true } => Transfer::Image,
            Self::Clipboard { image: false } => Transfer::Text,
            Self::File { drag: true, .. } => Transfer::DragDrop,
            Self::File { drag: false, .. } => Transfer::File,
        }
    }
    fn limit(&self) -> usize {
        match self {
            Self::Clipboard { .. } => 8 * 1024 * 1024,
            Self::File { .. } => 64 * 1024 * 1024,
        }
    }
}
#[derive(Serialize, Deserialize)]
pub enum Message {
    Paired,
    Pin(Vec<u8>),
    Invite(InviteId),
    Accepted(SessionId, Target),
    Input(wd_input::Input),
    Overlay(Spectator),
    Stats(Telemetry, wd_protocol::VideoProfile, wd_protocol::Chroma),
    Audio(Vec<u8>), // reserved legacy tag, rejected on the control path
    RequestIdr,
    NextFrame,
    Ping(u64),
    Pong(u64),
    Disconnect,
    Clipboard {
        image: bool,
        data: Vec<u8>,
    },
    File {
        name: String,
        data: Vec<u8>,
        drag: bool,
    },
    Wake([u8; 6]),
    Resume(SessionId),
    Begin(Upload, u32),
    Block(u32, Vec<u8>),
    Ready(
        SessionId,
        Target,
        wd_protocol::VideoProfile,
        wd_protocol::Permissions,
    ),
    View {
        pts_us: u64,
        stats: Telemetry,
        profile: wd_protocol::VideoProfile,
        chroma: wd_protocol::Chroma,
        encoder: String,
        loss_per_mille: Option<u16>,
        controlling: bool,
        slot: Option<wd_input::Slot>,
        marks: Vec<Spectator>,
    },
    Version(u16),
}
pub struct Peer<L> {
    pub keys: Keys,
    link: L,
}
async fn hello<L: Link>(link: &mut L) -> Result<Vec<u8>, Error> {
    match link.receive().await.map_err(|_| Unavailable)? {
        (Channel::ReliableControl, data) if data.len() <= 144 => Ok(data),
        _ => Err(Unauthorized),
    }
}
pub async fn connect<L: Link>(
    mut link: L,
    device: &Identity,
    other: DeviceId,
    client: bool,
    trust: &dyn KeyStore,
    review: impl FnOnce([u8; 32]),
) -> Result<Peer<L>, Error> {
    let handshake = async {
        let mut h = Exchange::new(device.id, other, client).map_err(|_| Unauthorized)?;
        if !client {
            h.read(&hello(&mut link).await?).map_err(|_| Unauthorized)?
        }
        link.send(
            Channel::ReliableControl,
            &h.write().map_err(|_| Unauthorized)?,
        )
        .await
        .map_err(|_| Unavailable)?;
        if client {
            h.read(&hello(&mut link).await?).map_err(|_| Unauthorized)?
        }
        let (proof, bytes) = h.prove(device).map_err(|_| Unauthorized)?;
        link.send(Channel::ReliableControl, &bytes)
            .await
            .map_err(|_| Unavailable)?;
        let verified = proof
            .verify(&hello(&mut link).await?)
            .map_err(|_| Unauthorized)?;
        review(verified.public());
        let keys = verified.finish(trust).map_err(|_| Unauthorized)?;
        // V2 adds PTS to View and multiplexes audio. Check the authenticated
        // wire version before either peer spends a one-time invitation.
        let mut peer = Peer { keys, link };
        peer.send_part(&Message::Version(wd_protocol::VERSION))
            .await?;
        if !matches!(peer.read().await?, Message::Version(wd_protocol::VERSION)) {
            return Err(Unauthorized);
        }
        Ok(peer)
    };
    tokio::time::timeout(Duration::from_secs(10), handshake)
        .await
        .map_err(|_| Unavailable)?
}
impl<L: Link> Peer<L> {
    pub async fn send(&mut self, message: &Message) -> Result<(), Error> {
        let (upload, bytes) = match message {
            Message::File { name, drag, data } if data.len() > BLOCK => (
                Upload::File {
                    name: name.clone(),
                    drag: *drag,
                },
                data,
            ),
            Message::Clipboard { image, data } if data.len() > BLOCK => {
                (Upload::Clipboard { image: *image }, data)
            }
            _ => return self.send_part(message).await,
        };
        if bytes.len() > upload.limit() {
            return Err(Unauthorized);
        }
        self.send_part(&Message::Begin(upload, bytes.len() as u32))
            .await?;
        for (i, chunk) in bytes.chunks(BLOCK).enumerate() {
            self.send_part(&Message::Block(i as u32, chunk.to_vec()))
                .await?;
        }
        Ok(())
    }
    fn seal_control(&mut self, message: &Message) -> Result<Vec<u8>, Error> {
        let bytes = wd_crypto::Secret::new(encode(message).map_err(|_| Unauthorized)?);
        self.keys.control.send(&bytes).map_err(|_| Unauthorized)
    }
    async fn send_part(&mut self, message: &Message) -> Result<(), Error> {
        let data = self.seal_control(message)?;
        self.link
            .send(Channel::ReliableControl, &data)
            .await
            .map_err(|_| Unavailable)
    }
    pub async fn read(&mut self) -> Result<Message, Error> {
        match self.link.receive().await.map_err(|_| Unavailable)? {
            (Channel::ReliableControl, bytes) => {
                let data = self
                    .keys
                    .control
                    .receive(&bytes)
                    .map_err(|_| Unauthorized)?;
                decode(&wd_crypto::Secret::new(data)).map_err(|_| Unauthorized)
            }
            _ => Err(Unauthorized),
        }
    }
    /// Only call after login. No allocation based on declared size, no
    /// interleaving, and each block has its own authenticated record.
    pub async fn read_for_host(
        &mut self,
        allowed: impl Fn(&Upload) -> bool,
    ) -> Result<Message, Error> {
        let message = self.read().await?;
        self.finish_upload(message, allowed).await
    }

    /// Once Begin has been consumed, drain its blocks before servicing video.
    pub async fn finish_upload(
        &mut self,
        message: Message,
        allowed: impl Fn(&Upload) -> bool,
    ) -> Result<Message, Error> {
        let Message::Begin(upload, total) = message else {
            return Ok(message);
        };
        let total = total as usize;
        if total <= BLOCK || total > upload.limit() || !allowed(&upload) {
            return Err(Unauthorized);
        }
        let mut data = Vec::new();
        for index in 0..total.div_ceil(BLOCK) {
            let Message::Block(n, bytes) = self.read().await? else {
                return Err(Unauthorized);
            };
            if n as usize != index
                || bytes.len() != BLOCK.min(total - data.len())
                || !allowed(&upload)
            {
                return Err(Unauthorized);
            }
            data.extend_from_slice(&bytes);
        }
        Ok(match upload {
            Upload::Clipboard { image } => Message::Clipboard { image, data },
            Upload::File { name, drag } => Message::File { name, data, drag },
        })
    }
    fn seal_video(&mut self, unit: &wd_codec::AccessUnit) -> Result<Vec<u8>, Error> {
        let mut frame = Vec::with_capacity(9 + unit.data.len());
        frame.extend_from_slice(&unit.sequence.to_be_bytes());
        frame.push(unit.keyframe as u8);
        frame.extend(&unit.data);
        self.keys.media.send(&frame).map_err(|_| Unauthorized)
    }
    pub async fn video(&mut self, unit: &wd_codec::AccessUnit) -> Result<(), Error> {
        let sealed = self.seal_video(unit)?;
        self.link
            .send(Channel::Video, &sealed)
            .await
            .map_err(|_| Unavailable)
    }
    pub async fn frame(&mut self) -> Result<wd_codec::AccessUnit, Error> {
        let (Channel::Video, data) = self.link.receive().await.map_err(|_| Unavailable)? else {
            return Err(Unauthorized);
        };
        let mut bytes = self.keys.media.receive(&data).map_err(|_| Unauthorized)?;
        if bytes.len() < 10 {
            return Err(Unauthorized);
        }
        let sequence = u64::from_be_bytes(bytes[..8].try_into().map_err(|_| Unauthorized)?);
        let keyframe = match bytes[8] {
            0 => false,
            1 => true,
            _ => return Err(Unauthorized),
        };
        bytes.drain(..9);
        Ok(wd_codec::AccessUnit {
            sequence,
            keyframe,
            data: bytes,
        })
    }
}
pub fn micros(d: Duration) -> u32 {
    d.as_micros().min(u32::MAX as u128) as u32
}
pub struct Pipeline<C> {
    pub source: C,
    pub codec: wd_codec::Ffmpeg,
    pub abr: wd_net::Abr,
}
impl<C: wd_capture::Capture<Surface = wd_capture::Pixels, Error = io::Error>> Pipeline<C> {
    pub fn next_unit(
        &mut self,
        network: (u32, u32, u16),
    ) -> io::Result<(wd_codec::AccessUnit, Telemetry)> {
        self.timed_unit(network)
            .map(|(unit, stats, _)| (unit, stats))
    }
    pub fn timed_unit(
        &mut self,
        network: (u32, u32, u16),
    ) -> io::Result<(wd_codec::AccessUnit, Telemetry, Instant)> {
        use wd_codec::VideoCodec;
        use wd_net::AdaptiveBitrate;
        let f = self.source.next_frame()?;
        let pts = f.ready;
        let capture_us = micros(f.ready.duration_since(f.start));
        let start = Instant::now();
        let unit = self.codec.encode(f)?;
        let mut stats = Telemetry {
            frame: unit.sequence,
            capture_us,
            encode_us: micros(start.elapsed()),
            rtt_us: network.0,
            jitter_us: network.1,
            decode_us: 0,
            render_us: 0,
            bitrate_kbps: self.abr.profile().max_kbps,
            reason: wd_protocol::AbrReason::Stable,
        };
        let decision = self.abr.update(&stats, network.2);
        stats.reason = decision.reason;
        // The decision applies to the next unit. Report the profile used for this frame.
        self.codec.reconfigure(self.abr.profile())?;
        Ok((unit, stats, pts))
    }
}
pub fn present(
    codec: &mut wd_codec::Ffmpeg,
    unit: wd_codec::AccessUnit,
    stats: &mut Telemetry,
    render: impl FnOnce(wd_capture::Pixels) -> io::Result<i64>,
) -> io::Result<i64> {
    use wd_codec::VideoCodec;
    if unit.sequence != stats.frame {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let start = Instant::now();
    let pixels = codec.decode(unit)?;
    stats.decode_us = micros(start.elapsed());
    let start = Instant::now();
    let texture = render(pixels)?;
    stats.render_us = micros(start.elapsed());
    Ok(texture)
}
#[derive(Serialize, Deserialize)]
pub enum Sound {
    Configure {
        epoch: u64,
        profile: wd_protocol::AudioProfile,
        listen: bool,
        mic: bool,
    },
    State {
        epoch: u64,
        listen: bool,
        mic: bool,
        reason: String,
    },
    Frame(u64, wd_audio::Packet),
}
pub struct AudioLink {
    socket: wd_net::AudioSocket,
    control: wd_crypto::Cipher,
    packets: wd_crypto::Datagrams,
}
impl AudioLink {
    pub fn send(&mut self, message: &Sound) -> Result<(), Error> {
        let bytes = encode(message).map_err(|_| Unauthorized)?;
        let media = matches!(message, Sound::Frame(..));
        let mut data = vec![media as u8];
        data.extend(
            if media {
                self.packets.send(&bytes)
            } else {
                self.control.send(&bytes)
            }
            .map_err(|_| Unauthorized)?,
        );
        self.socket.send(data, media).map_err(|_| Unavailable)
    }
    pub fn poll(&mut self) -> Result<Option<Sound>, Error> {
        let Some(data) = self.socket.poll().map_err(|_| Unavailable)? else {
            return Ok(None);
        };
        let (&kind, body) = data.split_first().ok_or(Unauthorized)?;
        let bytes = match kind {
            0 => self.control.receive(body),
            1 => self.packets.receive(body),
            _ => return Err(Unauthorized),
        };
        let bytes = match bytes {
            Err(wd_crypto::Error::Replay) if kind == 1 => return Ok(None),
            v => v.map_err(|_| Unauthorized)?,
        };
        let msg = decode(&bytes).map_err(|_| Unauthorized)?;
        if (kind == 1) != matches!(msg, Sound::Frame(..)) {
            return Err(Unauthorized);
        }
        Ok(Some(msg))
    }
}
impl Peer<wd_net::Socket> {
    pub fn with_audio(mut self) -> Result<(Peer<wd_net::Mux>, AudioLink), Error> {
        let (control, packets) = self.keys.take_audio().ok_or(Unavailable)?;
        let (link, socket) = self.link.multiplex();
        Ok((
            Peer {
                keys: self.keys,
                link,
            },
            AudioLink {
                socket,
                control,
                packets,
            },
        ))
    }
}
impl Peer<wd_net::Mux> {
    /// A send failure is terminal, just as for send() followed by video().
    pub fn queue_view(
        &mut self,
        view: &Message,
        unit: &wd_codec::AccessUnit,
    ) -> Result<tokio::sync::oneshot::Receiver<io::Result<()>>, Error> {
        if !matches!(view, Message::View { stats, .. } if stats.frame == unit.sequence) {
            return Err(Unauthorized);
        }
        let header = self.seal_control(view)?;
        let frame = self.seal_video(unit)?;
        self.link.queue_view(header, frame).map_err(|_| Unavailable)
    }

    pub fn migrate(&self, local: std::net::SocketAddr) -> io::Result<()> {
        self.link.migrate(local)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use wd_audit::LocalJournal;
    use wd_crypto::{HostPin, Secret, Trust, Vault};
    use wd_protocol::Permissions;
    #[test]
    fn ready_and_view_carry_grants_and_native_presentation_data() {
        let profile = wd_protocol::VideoProfile {
            width: 1920,
            height: 1080,
            fps: 144,
            codec: wd_protocol::Codec::H264,
            max_kbps: 12000,
            adaptive: true,
        };
        let grant = Permissions {
            pointer: true,
            ..Default::default()
        };
        let ready = Message::Ready(
            SessionId([7; 16]),
            Target::Window(13),
            profile.clone(),
            grant.clone(),
        );
        let bytes = encode(&ready).unwrap();
        let Message::Ready(_, target, actual, rights) = decode(&bytes).unwrap() else {
            panic!()
        };
        assert_eq!(
            (target, actual, rights),
            (Target::Window(13), profile.clone(), grant)
        );
        let stats = Telemetry {
            frame: 5,
            capture_us: 2,
            encode_us: 5,
            rtt_us: 8000,
            jitter_us: 200,
            decode_us: 0,
            render_us: 0,
            bitrate_kbps: 12000,
            reason: wd_protocol::AbrReason::PacketLoss,
        };
        let view = Message::View {
            pts_us: 9876,
            stats,
            profile,
            chroma: wd_protocol::Chroma::Yuv420,
            encoder: "Qsv".into(),
            loss_per_mille: Some(32),
            controlling: true,
            slot: Some(wd_input::Slot::P2),
            marks: vec![
                Spectator::Mark {
                    x: 0.1,
                    y: 0.9,
                    ttl_ms: 1000
                };
                64
            ],
        };
        let bytes = encode(&view).unwrap();
        let Message::View {
            marks,
            slot,
            loss_per_mille,
            ..
        } = decode(&bytes).unwrap()
        else {
            panic!()
        };
        assert_eq!(marks.len(), 64);
        assert_eq!(slot, Some(wd_input::Slot::P2));
        assert_eq!(loss_per_mille, Some(32));
    }
    #[derive(Default)]
    struct Store(std::collections::HashMap<String, Vec<u8>>);
    impl Vault for Store {
        fn load(&self, k: &str) -> Result<Option<Secret>, wd_crypto::Error> {
            Ok(self.0.get(k).cloned().map(Secret::new))
        }
        fn save(&mut self, k: &str, b: &[u8]) -> Result<(), wd_crypto::Error> {
            self.0.insert(k.into(), b.to_vec());
            Ok(())
        }
    }
    #[derive(Default, Clone)]
    struct Pads(std::sync::Arc<std::sync::Mutex<Vec<(wd_input::Slot, wd_input::GamepadState)>>>);
    impl wd_input::GamepadBackend for Pads {
        fn attach(&mut self, _: wd_input::Slot) -> Result<(), wd_input::Error> {
            Ok(())
        }
        fn detach(&mut self, _: wd_input::Slot) -> Result<(), wd_input::Error> {
            Ok(())
        }
        fn report(
            &mut self,
            slot: wd_input::Slot,
            state: &wd_input::GamepadState,
        ) -> Result<(), wd_input::Error> {
            self.0.lock().unwrap().push((slot, state.clone()));
            Ok(())
        }
    }
    #[test]
    fn four_players_swap_under_load_then_resume_neutral() {
        use wd_input::{GamepadState, Input, Slot::*, SLOTS};
        let b = Identity::generate();
        let dir = tempfile::tempdir().unwrap();
        let log = wd_audit::Journal::open(dir.path().join("audit"), Store::default()).unwrap();
        let pads = Pads::default();
        let mut host = Host::new(b.id, HostPin::new(b"123456").unwrap(), pads.clone(), log);
        let mut trust = Trust(Store::default());
        let players = SLOTS.map(|slot| {
            let a = Identity::generate();
            trust.approve(a.id, None, a.public()).unwrap();
            let mut x = Exchange::new(a.id, b.id, true).unwrap();
            let mut y = Exchange::new(b.id, a.id, false).unwrap();
            y.read(&x.write().unwrap()).unwrap();
            x.read(&y.write().unwrap()).unwrap();
            let (_, proof) = x.prove(&a).unwrap();
            let keys = y
                .prove(&b)
                .unwrap()
                .0
                .verify(&proof)
                .unwrap()
                .finish(&trust)
                .unwrap();
            let scope = Scope {
                target: Target::Game(1),
                permissions: Permissions {
                    gamepad: true,
                    gyro: true,
                    ..Default::default()
                },
            };
            let invite = host.invite(scope, Duration::from_secs(60)).unwrap();
            let id = host
                .accept(&keys, [127, 0, 0, 1].into(), Credential::Invite(invite))
                .unwrap();
            assert_eq!(
                host.input(id, Input::Pad(slot, GamepadState::default())),
                Err(Unauthorized)
            );
            host.control(id, true).unwrap();
            assert_eq!(host.current(id).unwrap().slot, Some(slot));
            (id, keys)
        });
        let gyro = || Input::Gyro {
            target: wd_protocol::GyroTarget::DualShock4,
            axes: [1.; 3],
        };
        for turn in 0..100 {
            for (i, (id, _)) in players.iter().enumerate() {
                let state = GamepadState {
                    buttons: 1 << i,
                    axes: [123; 6],
                    ..Default::default()
                };
                host.input(*id, Input::Pad(P1, state)).unwrap();
            }
            host.swap_gamepad_slots(P1, P2).unwrap();
            for (id, _) in &players {
                host.input(*id, gyro()).unwrap();
            }
            let mut reports = pads.0.lock().unwrap();
            assert_eq!(
                reports[4..6],
                [(P1, GamepadState::default()), (P2, GamepadState::default())]
            );
            for (i, (slot, state)) in reports[6..].iter().enumerate() {
                let moved = i < 2;
                assert_eq!(*slot, SLOTS[if moved && turn % 2 == 0 { 1 - i } else { i }]);
                assert_eq!(state.buttons, if moved { 0 } else { 1 << i });
                assert_eq!(state.axes, if moved { [0; 6] } else { [123; 6] });
            }
            reports.clear();
        }
        let (id, keys) = &players[2];
        host.lost(*id, Duration::from_secs(15));
        assert!(host.input(*id, gyro()).is_err());
        host.resume(*id, keys).unwrap();
        host.input(*id, gyro()).unwrap();
        assert_eq!(pads.0.lock().unwrap().last().unwrap().1.buttons, 0);
        host.verify_journal(host.journal().head()).unwrap();
        let count = host.journal().count();
        assert!(host.verify_journal([0; 32]).is_err());
        assert!(host.indicators().is_empty());
        assert_eq!(host.journal().count(), count);
        assert_eq!(
            host.accept(keys, [127, 0, 0, 1].into(), Credential::Paired),
            Err(Unavailable)
        );
    }
    #[tokio::test]
    async fn encrypted_guest_watchdog_and_audit() {
        let a = Identity::generate();
        let b = Identity::generate();
        let mut t = Trust(Store::default());
        for d in [&a, &b] {
            t.approve(d.id, None, d.public()).unwrap()
        }
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (tx, rx) = tokio::join!(
            tokio::net::TcpStream::connect(server.local_addr().unwrap()),
            server.accept()
        );
        let (socket, addr) = rx.unwrap();
        let (x, y) = tokio::join!(
            connect(
                wd_net::tcp(tx.unwrap()).unwrap(),
                &a,
                b.id,
                true,
                &t,
                |_| {}
            ),
            connect(wd_net::tcp(socket).unwrap(), &b, a.id, false, &t, |_| {})
        );
        let (mut client, mut server) = (x.unwrap(), y.unwrap());
        let dir = tempfile::tempdir().unwrap();
        let log = wd_audit::Journal::open(dir.path().join("audit"), Store::default()).unwrap();
        let mut host = Host::new(b.id, HostPin::new(b"123456").unwrap(), Pads::default(), log);
        let scope = Scope {
            target: Target::Window(7),
            permissions: Permissions {
                clipboard_text: true,
                microphone: true,
                keyboard: true,
                pointer: true,
                ..Default::default()
            },
        };
        let code = host.invite(scope.clone(), Duration::from_secs(60)).unwrap();
        client.send(&Message::Invite(code)).await.unwrap();
        let Message::Invite(code) = server.read().await.unwrap() else {
            panic!()
        };
        let id = host
            .accept(&server.keys, addr.ip(), Credential::Invite(code))
            .unwrap();
        assert_eq!(
            host.accept(&server.keys, addr.ip(), Credential::Invite(code)),
            Err(AlreadyUsed)
        );
        assert!(!host.indicators()[0].microphone);
        assert_eq!(host.set_audio(id, true, false), Err(Unauthorized));
        host.set_audio(id, false, true).unwrap();
        assert!(host.indicators()[0].microphone);
        host.audio_policy(id, false, true, false).unwrap();
        assert!(!host.indicators()[0].microphone);
        assert_eq!(host.set_audio(id, false, true), Err(Unauthorized));
        assert!(host.clipboard(id, false, None).is_err());
        assert_eq!(
            host.input(
                id,
                wd_input::Input::Key {
                    scan: 30,
                    down: true
                }
            ),
            Err(Unauthorized)
        );
        assert_eq!(
            host.input(
                id,
                wd_input::Input::Mouse {
                    dx: 1,
                    dy: 1,
                    buttons: 1
                }
            ),
            Err(Unauthorized)
        );
        assert!(host.observe(id, &Spectator::GrantControl(a.id)).is_err());
        host.control(id, true).unwrap();
        assert_eq!(host.wake_saved(id, Some([2; 6])), Err(Unauthorized));
        assert_eq!(host.clipboard(id, false, None).unwrap(), Vec::<u8>::new());
        assert!(host.clipboard(id, true, None).is_err());
        for drag in [true, false] {
            assert_eq!(
                host.file(id, dir.path(), "sample.txt", b"sample", drag),
                Err(Unauthorized)
            );
            assert!(!dir.path().join("sample.txt").exists());
        }
        let payload = vec![b'a'; BLOCK * 3 + 13];
        let msg = Message::Clipboard {
            image: false,
            data: payload.clone(),
        };
        let (sent, received) = tokio::join!(
            client.send(&msg),
            server.read_for_host(|u| host.permit_upload(id, u).is_ok())
        );
        sent.unwrap();
        let Message::Clipboard { image: false, data } = received.unwrap() else {
            panic!()
        };
        assert_eq!(data, payload);
        assert!(host.store_clipboard(id, true, vec![0; 8]).is_err());
        host.store_clipboard(id, false, data).unwrap();
        assert_eq!(host.clipboard(id, false, None).unwrap(), payload);
        client
            .send(&Message::Begin(
                Upload::File {
                    name: "a.txt".into(),
                    drag: false,
                },
                70000,
            ))
            .await
            .unwrap();
        assert!(server
            .read_for_host(|u| host.permit_upload(id, u).is_ok())
            .await
            .is_err());
        host.allow_pin(Some(scope.clone())).unwrap();
        let pin_session = host
            .accept(&server.keys, addr.ip(), Credential::Pin(b"123456"))
            .unwrap();
        host.lost(pin_session, Duration::from_secs(15));
        host.allow_pin(None).unwrap();
        assert_eq!(host.resume(pin_session, &server.keys), Err(Unauthorized));
        assert!(host.current(id).is_ok());
        let next = host.invite(scope, Duration::from_secs(60)).unwrap();
        let other = host
            .accept(&server.keys, addr.ip(), Credential::Invite(next))
            .unwrap();
        host.control(other, true).unwrap();
        assert!(host.clipboard(other, false, None).unwrap().is_empty());
        assert!(host.clipboard(id, false, None).is_err());
        assert_eq!(
            host.indicators().iter().filter(|i| i.controlling).count(),
            1
        );
        host.lost(other, Duration::ZERO);
        assert!(host.lifetime(other).is_err());
        assert!(host.resume(other, &server.keys).is_err());
        // Two clients may listen to the same seat. Only one can drive its mic.
        let mut join = |seat| {
            let code = host
                .invite(
                    Scope {
                        target: Target::Workspace(wd_protocol::WorkspaceId([seat; 16])),
                        permissions: Permissions {
                            audio: true,
                            microphone: true,
                            ..Default::default()
                        },
                    },
                    Duration::from_secs(60),
                )
                .unwrap();
            host.accept(&server.keys, addr.ip(), Credential::Invite(code))
                .unwrap()
        };
        let first = join(1);
        let same = join(1);
        let separate = join(2);
        host.set_audio(first, true, true).unwrap();
        host.set_audio(same, true, false).unwrap();
        assert_eq!(host.set_audio(same, true, true), Err(Unavailable));
        host.set_audio(separate, true, true).unwrap();
        host.lost(first, Duration::from_secs(15));
        assert!(host.audio_state(first).is_err());
        host.set_audio(same, true, true).unwrap();
        host.audio_policy(same, true, true, false).unwrap();
        assert!(!host.audio_state(same).unwrap().listening);
        assert!(host.audio_state(separate).unwrap().microphone);
        for sid in [first, same] {
            host.terminate(sid);
        }
        let mut active = host.lifetime(separate).unwrap();
        let mut suspended = host.lifetime(id).unwrap();
        let active_end = host.current(separate).unwrap().expires_unix_ms.unwrap();
        let end = host.current(id).unwrap().expires_unix_ms.unwrap();
        host.lost(id, Duration::from_secs(120));
        assert!(host.current(id).is_err());
        host.watchdog(Instant::now(), end.max(active_end));
        assert!(active.changed().await.is_err());
        assert!(suspended.changed().await.is_err());
        assert!(host.indicators().is_empty());
        assert!(host.resume(id, &server.keys).is_err());
        host.journal().verify(host.journal().head()).unwrap();
        let entries = (0..host.journal().count())
            .map(|i| host.journal().read(i).unwrap().unwrap().record.event)
            .collect::<Vec<_>>();
        assert_eq!(
            entries
                .iter()
                .filter(|e| matches!(e, wd_audit::Event::Microphone(true)))
                .count(),
            4
        );
        assert!(entries
            .iter()
            .any(|e| matches!(e, wd_audit::Event::Control(false))));
        assert!(entries
            .iter()
            .any(|e| matches!(e, wd_audit::Event::Suspended)));
        assert!(matches!(
            entries.last(),
            Some(wd_audit::Event::Disconnected)
        ));
    }

    mod loopback {
        include!("loopback.rs");
    }

    #[tokio::test]
    async fn encrypted_quic_media_and_telemetry() {
        use wd_capture::{Capture, Frame, Pixels};
        use wd_codec::{Backend, Ffmpeg};
        use wd_net::{Listener, Socket};
        use wd_protocol::{Chroma, Codec, VideoProfile};
        struct ColorBars;
        impl Capture for ColorBars {
            type Surface = Pixels;
            type Error = io::Error;
            fn start(&mut self, source: Target) -> io::Result<()> {
                if source != Target::Window(7) {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                Ok(())
            }
            fn next_frame(&mut self) -> io::Result<Frame<Pixels>> {
                let start = Instant::now();
                let mut bgra = Vec::new();
                for _ in 0..128 {
                    for x in 0..128 {
                        bgra.extend(if x < 64 {
                            [0, 0, 255, 255]
                        } else {
                            [255, 0, 0, 255]
                        })
                    }
                }
                Ok(Frame {
                    sequence: 13,
                    start,
                    ready: Instant::now(),
                    surface: Pixels {
                        width: 128,
                        height: 128,
                        bgra,
                    },
                })
            }
            fn stop(&mut self) {}
        }
        if std::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .is_err()
        {
            return;
        }
        let a = Identity::generate();
        let b = Identity::generate();
        let mut t = Trust(Store::default());
        for d in [&a, &b] {
            t.approve(d.id, None, d.public()).unwrap()
        }
        let (listener, certificate) = Listener::bind("127.0.0.1:0".parse().unwrap(), "quic")
            .await
            .unwrap();
        let server = async {
            let (socket, _) = listener.accept().await.unwrap();
            connect(socket, &b, a.id, false, &t, |_| {}).await.unwrap()
        };
        let client = async {
            let socket = Socket::dial(listener.local_addr().unwrap(), certificate)
                .await
                .unwrap();
            connect(socket, &a, b.id, true, &t, |_| {}).await.unwrap()
        };
        let (host, guest) = tokio::join!(server, client);
        let (mut host, mut audio) = host.with_audio().unwrap();
        let (mut guest, mut sound) = guest.with_audio().unwrap();
        let p = wd_protocol::AudioProfile::default();
        sound
            .send(&Sound::Configure {
                epoch: 1,
                profile: p.clone(),
                listen: true,
                mic: true,
            })
            .unwrap();
        let voice = p.voice();
        let mut mic = wd_audio::Encoder::new(&voice).unwrap();
        sound
            .send(&Sound::Frame(
                1,
                wd_audio::Packet {
                    seq: 0,
                    pts_us: 5,
                    opus: mic.encode(&[0.1; 240]).unwrap(),
                },
            ))
            .unwrap();
        // QUIC datagrams can overtake stream messages.
        tokio::time::timeout(Duration::from_secs(2), async {
            let (mut control, mut pcm) = (false, false);
            while !(control && pcm) {
                match audio.poll().unwrap() {
                    Some(Sound::Configure {
                        epoch: 1,
                        listen: true,
                        mic: true,
                        ..
                    }) => control = true,
                    Some(Sound::Frame(1, packet)) => {
                        wd_audio::Decoder::new(&voice)
                            .unwrap()
                            .decode(&packet.opus, false, &mut [0.; 240])
                            .unwrap();
                        pcm = true;
                    }
                    None => tokio::task::yield_now().await,
                    _ => panic!(),
                }
            }
        })
        .await
        .unwrap();
        let mut encoder = wd_audio::Encoder::new(&p).unwrap();
        audio
            .send(&Sound::Frame(
                1,
                wd_audio::Packet {
                    seq: 5,
                    pts_us: 123,
                    opus: encoder.encode(&[0.1; 480]).unwrap(),
                },
            ))
            .unwrap();
        let got = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let Some(v) = sound.poll().unwrap() {
                    break v;
                }
                tokio::task::yield_now().await
            }
        })
        .await
        .unwrap();
        let Sound::Frame(1, packet) = got else {
            panic!()
        };
        assert_eq!(packet.pts_us, 123);
        wd_audio::Decoder::new(&p)
            .unwrap()
            .decode(&packet.opus, false, &mut [0.; 480])
            .unwrap();
        let profile = VideoProfile {
            width: 128,
            height: 128,
            fps: 60,
            codec: Codec::H264,
            max_kbps: 2000,
            adaptive: true,
        };
        let codec = || Ffmpeg::new(Backend::Software, profile.clone(), Chroma::Yuv420).unwrap();
        let mut pipeline = Pipeline {
            source: ColorBars,
            codec: codec(),
            abr: wd_net::Abr::new(profile.clone()).unwrap(),
        };
        pipeline.source.start(Target::Window(7)).unwrap();
        for _ in 0..2 {
            pipeline.next_unit((10000, 500, 40)).unwrap();
        }
        let (unit, timing) = pipeline.next_unit((10000, 500, 40)).unwrap();
        assert_eq!(timing.bitrate_kbps, profile.max_kbps);
        assert_eq!(timing.reason, wd_protocol::AbrReason::PacketLoss);
        assert_eq!(pipeline.abr.profile().max_kbps, 1600);
        host.send(&Message::Stats(
            timing.clone(),
            profile.clone(),
            Chroma::Yuv420,
        ))
        .await
        .unwrap();
        host.video(&unit).await.unwrap();
        // Queue the real View + Video path as well, then a control reply.
        // The reply cannot split the pair, even without awaiting the writer.
        let view = Message::View {
            pts_us: 321,
            stats: timing.clone(),
            profile: profile.clone(),
            chroma: Chroma::Yuv420,
            encoder: "Software".into(),
            loss_per_mille: Some(40),
            controlling: false,
            slot: None,
            marks: vec![],
        };
        assert!(host.queue_view(&Message::Ping(1), &unit).is_err());
        let written = host.queue_view(&view, &unit).unwrap();
        host.send(&Message::Pong(9)).await.unwrap();
        written.await.unwrap().unwrap();
        let Message::Stats(mut observed, received_profile, Chroma::Yuv420) =
            guest.read().await.unwrap()
        else {
            panic!()
        };
        assert_eq!(timing, observed);
        assert_eq!(received_profile, profile);
        let frame = guest.frame().await.unwrap();
        assert!(
            matches!(guest.read().await.unwrap(), Message::View { stats, .. } if stats == timing)
        );
        let queued = guest.frame().await.unwrap();
        assert_eq!(queued.sequence, unit.sequence);
        assert_eq!(queued.data, unit.data);
        assert!(matches!(guest.read().await.unwrap(), Message::Pong(9)));
        let texture = present(&mut codec(), frame, &mut observed, |pix| {
            assert!(pix.bgra[2] > 240 && pix.bgra[4 * 96] > 240);
            Ok(77)
        })
        .unwrap();
        assert_eq!(texture, 77);
        assert_eq!(observed.frame, 13);
        assert!(observed.decode_us > 0);
        assert_eq!(observed.milliseconds()[2..4], [10., 0.5]);
    }
}
