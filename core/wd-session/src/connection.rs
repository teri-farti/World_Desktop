use super::*;
use serde::{Deserialize, Serialize};
use std::io;
use wd_crypto::{Exchange, Identity, KeyStore, Keys};
use wd_net::{Channel, Link};
use wd_protocol::{decode, encode, Spectator, Target, Telemetry};
use Error::*;

#[derive(Serialize, Deserialize)]
pub enum Message {
    Paired,
    Pin(Vec<u8>),
    Invite(InviteId),
    Accepted(SessionId, Target),
    Input(wd_input::Input),
    Overlay(Spectator),
    Stats(Telemetry),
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
        let bytes = encode(message).map_err(|_| Unauthorized)?;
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
                decode(&data).map_err(|_| Unauthorized)
            }
            _ => Err(Unauthorized),
        }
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
                pointer: true,
                ..Default::default()
            },
        };
        let code = host.invite(scope, Duration::from_secs(60)).unwrap();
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
        let end = host.current(id).unwrap().expires_unix_ms.unwrap();
        host.lost(id, Duration::from_secs(120));
        assert!(host.current(id).is_err());
        host.watchdog(Instant::now(), end);
        assert!(host.indicators().is_empty());
        assert!(host.resume(id, &server.keys).is_err());
        host.journal().verify(host.journal().head()).unwrap();
        assert_eq!(host.journal().count(), 3)
    }
}
