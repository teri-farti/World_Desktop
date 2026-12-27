use wd_protocol::{AbrReason, RouteToken, Telemetry};
pub enum Transport {
    Quic,
    WebRtc { stun: String, turn: Option<String> },
    UsbAdbReverse { port: u16 },
    Bluetooth,
}
pub enum Channel {
    ReliableControl,
    Video,
    Audio,
    Input,
}
#[allow(async_fn_in_trait)]
pub trait Link {
    async fn send(&mut self, channel: Channel, sealed: &[u8]) -> std::io::Result<()>;
    async fn receive(&mut self) -> std::io::Result<(Channel, Vec<u8>)>;
}
pub struct Decision {
    pub kbps: u32,
    pub reason: AbrReason,
}
pub trait AdaptiveBitrate {
    fn update(&mut self, sample: &Telemetry, loss_per_mille: u16) -> Decision;
}
pub enum WakeTarget {
    Lan([u8; 6]),
    Relay { agent: RouteToken, sealed: Vec<u8> },
}
pub trait WakeOnLan {
    fn wake(&self, target: WakeTarget) -> std::io::Result<()>;
}
mod multiplex;
mod transport;
pub use multiplex::*;
use std::io;
pub use transport::*;
use wd_protocol::{BlindEnvelope, VideoProfile};
pub struct Abr {
    profile: VideoProfile,
    kbps: u32,
    fps: u16,
    scale: u16,
    good: u16,
    bad: u8,
    cooldown: u16,
    baseline: u32,
}
impl Abr {
    pub fn new(profile: VideoProfile) -> io::Result<Self> {
        profile.validate()?;
        Ok(Self {
            kbps: profile.max_kbps,
            fps: profile.fps,
            scale: 100,
            profile,
            good: 0,
            bad: 0,
            cooldown: 0,
            baseline: 0,
        })
    }
    pub fn profile(&self) -> VideoProfile {
        let scale = |v: u32| ((v * self.scale as u32 / 100) & !1).max(64);
        VideoProfile {
            width: scale(self.profile.width),
            height: scale(self.profile.height),
            fps: self.fps,
            max_kbps: self.kbps,
            ..self.profile.clone()
        }
    }
}
impl AdaptiveBitrate for Abr {
    fn update(&mut self, s: &Telemetry, loss: u16) -> Decision {
        use AbrReason::*;
        let mut reason = Stable;
        if s.rtt_us > 0 {
            // Age the floor so a route change does not cause permanent congestion.
            if self.baseline == 0 || s.rtt_us < self.baseline {
                self.baseline = s.rtt_us;
            } else {
                self.baseline += (s.rtt_us - self.baseline) / 64;
            }
        }
        if self.profile.adaptive {
            reason = if loss >= 20 {
                PacketLoss
            } else if s.rtt_us > self.baseline.saturating_add(35_000) {
                RttSpike
            } else if s.encode_us > 1_000_000 / self.fps as u32 {
                EncoderOverload
            } else if s.jitter_us > 15_000 {
                Jitter
            } else {
                Stable
            };
            self.cooldown = self.cooldown.saturating_sub(1);
            if reason != Stable {
                self.good = 0;
                self.bad = self.bad.saturating_add(1);
                // Changing the profile restarts FFmpeg. Ignore isolated stalls
                // and allow the new encoder a quarter-second to settle.
                if self.bad < 3 || self.cooldown != 0 {
                    return Decision {
                        kbps: self.kbps,
                        reason: Stable,
                    };
                }
                self.bad = 0;
                self.cooldown = self.fps.div_ceil(4);
                self.kbps = (self.kbps * 4 / 5).max(128);
                if reason == EncoderOverload || self.kbps < self.profile.max_kbps / 2 {
                    self.fps = (self.fps * 4 / 5).max(30);
                    self.scale = self.scale.saturating_sub(10).max(50)
                }
            } else {
                self.bad = 0;
                if self.kbps == self.profile.max_kbps
                    && self.fps == self.profile.fps
                    && self.scale == 100
                {
                    return Decision {
                        kbps: self.kbps,
                        reason,
                    };
                }
                self.good += 1;
                if self.good >= self.fps.div_ceil(2) {
                    self.good = 0;
                    reason = Recovery;
                    self.cooldown = self.fps.div_ceil(4);
                    self.kbps = (self.kbps + self.profile.max_kbps / 10).min(self.profile.max_kbps);
                    self.fps = (self.fps + 5).min(self.profile.fps);
                    self.scale = (self.scale + 5).min(100);
                }
            }
        }
        Decision {
            kbps: self.kbps,
            reason,
        }
    }
}
pub fn magic_packet(mac: [u8; 6]) -> [u8; 102] {
    let mut packet = [0xff; 102];
    for chunk in packet[6..].as_chunks_mut::<6>().0 {
        chunk.copy_from_slice(&mac)
    }
    packet
}
pub fn wake_lan(mac: [u8; 6], target: std::net::SocketAddrV4) -> io::Result<()> {
    let udp = std::net::UdpSocket::bind("0.0.0.0:0")?;
    udp.set_broadcast(true)?;
    udp.send_to(&magic_packet(mac), target)?;
    Ok(())
}
pub struct Mailbox {
    base: String,
    http: reqwest::blocking::Client,
}
fn http(e: reqwest::Error) -> io::Error {
    io::Error::other(e.without_url())
}
impl Mailbox {
    pub fn new(base: &str) -> io::Result<Self> {
        let url = reqwest::Url::parse(base).map_err(io::Error::other)?;
        if !(url.scheme() == "https"
            || url.scheme() == "http"
                && matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost")))
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let http = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(8))
            .build()
            .map_err(http)?;
        Ok(Self {
            base: base.trim_end_matches('/').into(),
            http,
        })
    }
    fn post(&self, path: &str) -> reqwest::blocking::RequestBuilder {
        self.http.post(format!("{}/v1/{path}", self.base))
    }
    pub fn register(&self) -> io::Result<(RouteToken, RouteToken)> {
        use io::Read;
        let mut reply = self.post("register").send().map_err(http)?;
        if reply.status() != reqwest::StatusCode::OK {
            return Err(io::Error::other("Registration failed"));
        }
        let (mut route, mut reader) = ([0; 32], [0; 32]);
        reply.read_exact(&mut route)?;
        reply.read_exact(&mut reader)?;
        if reply.read(&mut [0])? != 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok((RouteToken(route), RouteToken(reader)))
    }
    pub fn forward(&self, e: BlindEnvelope) -> io::Result<()> {
        let r = self
            .post("send")
            .header("wd-route", hex::encode(e.destination.0))
            .body(e.ciphertext)
            .send()
            .map_err(http)?;
        if r.status().as_u16() != 202 {
            return Err(io::Error::other("delivery rejected"));
        }
        Ok(())
    }
    pub fn receive(&self, id: RouteToken, read: RouteToken) -> io::Result<Option<BlindEnvelope>> {
        use io::Read;
        let mut ciphertext = Vec::new();
        let reply = self
            .post("receive")
            .header("wd-route", hex::encode(id.0))
            .header("wd-read", hex::encode(read.0))
            .send()
            .map_err(http)?;
        if reply.status() != reqwest::StatusCode::OK {
            return Err(io::Error::other("Mailbox unavailable"));
        }
        reply
            .take((wd_protocol::MAX_CONTROL_BYTES + 1) as u64)
            .read_to_end(&mut ciphertext)?;
        if !ciphertext.is_empty()
            && !(wd_protocol::MIN_ENVELOPE_BYTES..=wd_protocol::MAX_CONTROL_BYTES)
                .contains(&ciphertext.len())
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok((!ciphertext.is_empty()).then_some(BlindEnvelope {
            destination: id,
            ciphertext,
        }))
    }
}
impl WakeOnLan for Mailbox {
    fn wake(&self, target: WakeTarget) -> io::Result<()> {
        match target {
            WakeTarget::Lan(mac) => wake_lan(
                mac,
                std::net::SocketAddrV4::new(std::net::Ipv4Addr::BROADCAST, 9),
            ),
            WakeTarget::Relay { agent, sealed } => self.forward(BlindEnvelope {
                destination: agent,
                ciphertext: sealed,
            }),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mailbox_requires_exact_registration_and_bounded_receipts() {
        use std::io::{BufRead, BufReader, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mailbox = Mailbox::new(&format!("http://{}", server.local_addr().unwrap())).unwrap();
        let worker = std::thread::spawn(move || {
            for (status, size) in [
                (200, 63),
                (200, 65),
                (302, 64),
                (200, 64),
                (200, 24),
                (200, 65537),
                (200, 0),
                (200, 25),
            ] {
                let (mut socket, _) = server.accept().unwrap();
                for line in BufReader::new(&socket).lines() {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                write!(socket, "HTTP/1.1 {status} Response\r\nConnection: close\r\nContent-Length: {size}\r\n\r\n").unwrap();
                socket.write_all(&vec![4; size]).unwrap();
            }
        });
        for _ in 0..3 {
            assert!(mailbox.register().is_err());
        }
        let (route, reader) = mailbox.register().unwrap();
        for _ in 0..2 {
            assert!(mailbox.receive(route, reader).is_err());
        }
        assert!(mailbox.receive(route, reader).unwrap().is_none());
        assert_eq!(
            mailbox.receive(route, reader).unwrap().unwrap().ciphertext,
            vec![4; 25]
        );
        worker.join().unwrap();
    }

    #[test]
    fn adaptation_and_recovery() {
        let mut a = Abr::new(VideoProfile {
            width: 1920,
            height: 1080,
            fps: 120,
            codec: wd_protocol::Codec::H264,
            max_kbps: 10000,
            adaptive: true,
        })
        .unwrap();
        let mut t = Telemetry {
            frame: 0,
            capture_us: 0,
            encode_us: 500,
            rtt_us: 12000,
            jitter_us: 0,
            decode_us: 0,
            render_us: 0,
            bitrate_kbps: 10000,
            reason: AbrReason::Stable,
        };
        let original = a.profile();
        for _ in 0..120 {
            assert_eq!(a.update(&t, 50).reason, AbrReason::Stable);
            a.update(&t, 0);
        }
        assert_eq!(a.profile(), original);
        for _ in 0..2 {
            a.update(&t, 50);
        }
        assert_eq!(a.update(&t, 50).reason, AbrReason::PacketLoss);
        assert_eq!(a.profile().max_kbps, 8000);
        t.rtt_us = 90000;
        for _ in 0..29 {
            assert_eq!(a.update(&t, 0).kbps, 8000);
        }
        assert_eq!(a.update(&t, 0).reason, AbrReason::RttSpike);
        t.rtt_us = 15000;
        t.encode_us = 10000;
        for _ in 0..29 {
            a.update(&t, 0);
        }
        assert_eq!(a.update(&t, 0).reason, AbrReason::EncoderOverload);
        assert!(a.profile().width < 1920);
        t.encode_us = 100;
        for _ in 1..a.profile().fps.div_ceil(2) {
            assert_eq!(a.update(&t, 0).reason, AbrReason::Stable);
        }
        assert_eq!(a.update(&t, 0).reason, AbrReason::Recovery);
        for _ in 0..600 {
            a.update(&t, 0);
        }
        assert_eq!(a.profile(), original);
        let mut stable = Abr::new(original.clone()).unwrap();
        t.rtt_us = 170000;
        for _ in 0..240 {
            stable.update(&t, 0);
        }
        assert_eq!(stable.profile(), original);
        t.jitter_us = 16000;
        for _ in 0..2 {
            stable.update(&t, 0);
        }
        assert_eq!(stable.update(&t, 0).reason, AbrReason::Jitter);
    }
    #[test]
    fn wol_loopback_delivers_all_sixteen_mac_repetitions() {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .unwrap();
        let std::net::SocketAddr::V4(addr) = socket.local_addr().unwrap() else {
            unreachable!()
        };
        let mac = [2, 3, 4, 5, 6, 7];
        wake_lan(mac, addr).unwrap();
        let mut packet = [0; 128];
        assert_eq!(socket.recv(&mut packet).unwrap(), 102);
        assert_eq!(&packet[..6], &[255; 6]);
        for chunk in packet[6..102].as_chunks::<6>().0 {
            assert_eq!(*chunk, mac);
        }
    }

    #[test]
    fn magic() {
        let b = magic_packet([7; 6]);
        assert_eq!(b[..6], [255; 6]);
        assert_eq!(b[6..], [7; 96])
    }
}
