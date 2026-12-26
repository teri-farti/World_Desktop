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
    Audio(Vec<u8>),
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
        stats: Telemetry,
        profile: wd_protocol::VideoProfile,
        chroma: wd_protocol::Chroma,
        encoder: String,
        loss_per_mille: Option<u16>,
        controlling: bool,
        slot: Option<wd_input::Slot>,
        marks: Vec<Spectator>,
    },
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
        Ok(Peer { keys, link })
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
    async fn send_part(&mut self, message: &Message) -> Result<(), Error> {
        let bytes = wd_crypto::Secret::new(encode(message).map_err(|_| Unauthorized)?);
        let data = self.keys.control.send(&bytes).map_err(|_| Unauthorized)?;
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
    pub async fn video(&mut self, unit: &wd_codec::AccessUnit) -> Result<(), Error> {
        let mut frame = unit.sequence.to_be_bytes().to_vec();
        frame.push(unit.keyframe as u8);
        frame.extend(&unit.data);
        let sealed = self.keys.media.send(&frame).map_err(|_| Unauthorized)?;
        self.link
            .send(Channel::Video, &sealed)
            .await
            .map_err(|_| Unavailable)
    }
    pub async fn frame(&mut self) -> Result<wd_codec::AccessUnit, Error> {
        let (Channel::Video, data) = self.link.receive().await.map_err(|_| Unavailable)? else {
            return Err(Unauthorized);
        };
        let bytes = self.keys.media.receive(&data).map_err(|_| Unauthorized)?;
        if bytes.len() < 10 {
            return Err(Unauthorized);
        }
        Ok(wd_codec::AccessUnit {
            sequence: u64::from_be_bytes(bytes[..8].try_into().unwrap()),
            keyframe: bytes[8] != 0,
            data: bytes[9..].to_vec(),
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
        use wd_codec::VideoCodec;
        use wd_net::AdaptiveBitrate;
        let f = self.source.next_frame()?;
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
        stats.bitrate_kbps = decision.kbps;
        self.codec.reconfigure(self.abr.profile())?;
        Ok((unit, stats))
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
impl Peer<wd_net::Socket> {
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
    #[cfg(windows)]
    type Pads = wd_input::ViGEmBus;
    #[cfg(target_os = "linux")]
    type Pads = wd_input::Uinput;
    #[cfg(any(windows, target_os = "linux"))]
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
        assert!(host.clipboard(id, false, None).is_err());
        assert!(host.observe(id, &Spectator::GrantControl(a.id)).is_err());
        host.control(id, true).unwrap();
        assert_eq!(host.clipboard(id, false, None).unwrap(), Vec::<u8>::new());
        assert!(host.clipboard(id, true, None).is_err());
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
        assert!(host.clipboard(id, false, None).is_err());
        assert_eq!(
            host.indicators().iter().filter(|i| i.controlling).count(),
            1
        );
        host.terminate(other);
        let end = host.current(id).unwrap().expires_unix_ms.unwrap();
        host.lost(id, Duration::from_secs(120));
        assert!(host.current(id).is_err());
        host.watchdog(Instant::now(), end);
        assert!(host.indicators().is_empty());
        assert!(host.resume(id, &server.keys).is_err());
        host.journal().verify(host.journal().head()).unwrap();
        let entries = (0..host.journal().count())
            .map(|i| host.journal().read(i).unwrap().unwrap().record.event)
            .collect::<Vec<_>>();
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
        let (mut host, mut guest) = tokio::join!(server, client);
        let profile = VideoProfile {
            width: 128,
            height: 128,
            fps: 60,
            codec: Codec::H264,
            max_kbps: 2000,
            adaptive: false,
        };
        let codec = || Ffmpeg::new(Backend::Software, profile.clone(), Chroma::Yuv420).unwrap();
        let mut pipeline = Pipeline {
            source: ColorBars,
            codec: codec(),
            abr: wd_net::Abr::new(profile.clone()).unwrap(),
        };
        pipeline.source.start(Target::Window(7)).unwrap();
        let (unit, timing) = pipeline.next_unit((10000, 500, 0)).unwrap();
        host.send(&Message::Stats(
            timing.clone(),
            profile.clone(),
            Chroma::Yuv420,
        ))
        .await
        .unwrap();
        host.video(&unit).await.unwrap();
        let Message::Stats(mut observed, received_profile, Chroma::Yuv420) =
            guest.read().await.unwrap()
        else {
            panic!()
        };
        assert_eq!(timing, observed);
        assert_eq!(received_profile, profile);
        let frame = guest.frame().await.unwrap();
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
