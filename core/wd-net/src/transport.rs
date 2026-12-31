use super::{Channel, Link};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use std::{io, net::SocketAddr, process::Command, sync::Arc, time::Duration};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
pub struct Framed<R, W> {
    pub(super) rx: R,
    pub(super) tx: W,
}
fn limit(c: &Channel) -> usize {
    match c {
        Channel::Audio => 1500,
        Channel::Video => 16 * 1024 * 1024,
        _ => wd_protocol::MAX_CONTROL_BYTES + 24,
    }
}
impl<R: AsyncRead + Unpin, W: AsyncWrite + Unpin> Link for Framed<R, W> {
    async fn send(&mut self, c: Channel, data: &[u8]) -> io::Result<()> {
        write_record(&mut self.tx, c, data).await
    }
    async fn receive(&mut self) -> io::Result<(Channel, Vec<u8>)> {
        read_record(&mut self.rx).await
    }
}
pub(super) async fn write_record(
    tx: &mut (impl AsyncWrite + Unpin),
    c: Channel,
    data: &[u8],
) -> io::Result<()> {
    if data.is_empty() || data.len() > limit(&c) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // TCP_NODELAY is intentional. Submit a complete record in one syscall
    // instead of emitting two tiny segments before each payload.
    let mut header = [0; 5];
    header[0] = c as u8;
    header[1..].copy_from_slice(&(data.len() as u32).to_be_bytes());
    if tx.is_write_vectored() {
        let mut parts = [io::IoSlice::new(&header), io::IoSlice::new(data)];
        let mut remaining = &mut parts[..];
        while !remaining.is_empty() {
            let written = tx.write_vectored(remaining).await?;
            if written == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            io::IoSlice::advance_slices(&mut remaining, written);
        }
    } else {
        tx.write_all(&header).await?;
        tx.write_all(data).await?;
    }
    tx.flush().await
}
pub(super) async fn read_record(
    rx: &mut (impl AsyncRead + Unpin),
) -> io::Result<(Channel, Vec<u8>)> {
    let mut header = [0; 5];
    rx.read_exact(&mut header).await?;
    let [channel, a, b, c, d] = header;
    let n = u32::from_be_bytes([a, b, c, d]) as usize;
    let c = match channel {
        0 => Channel::ReliableControl,
        1 => Channel::Video,
        2 => Channel::Audio,
        3 => Channel::Input,
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    if n == 0 || n > limit(&c) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut data = vec![0; n];
    rx.read_exact(&mut data).await?;
    Ok((c, data))
}
pub type TcpLink = Framed<tokio::net::tcp::OwnedReadHalf, tokio::net::tcp::OwnedWriteHalf>;
pub fn tcp(socket: tokio::net::TcpStream) -> io::Result<TcpLink> {
    socket.set_nodelay(true)?;
    let (rx, tx) = socket.into_split();
    Ok(Framed { rx, tx })
}
fn adb() -> Command {
    #[cfg(windows)]
    if let Some(exe) = std::env::current_exe()
        .ok()
        .and_then(|path| Some(path.parent()?.join("extras/platform-tools/adb.exe")))
        .filter(|path| path.is_file())
    {
        return Command::new(exe);
    }
    Command::new("adb")
}
pub struct UsbReverse {
    port: String,
    pub listener: tokio::net::TcpListener,
}
impl UsbReverse {
    pub async fn bind(port: u16) -> io::Result<Self> {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?;
        let port = format!("tcp:{}", listener.local_addr()?.port());
        if !adb()
            .args(["reverse", "--no-rebind", &port, &port])
            .status()?
            .success()
        {
            return Err(io::Error::other("adb reverse failed"));
        }
        Ok(Self { port, listener })
    }
}
impl Drop for UsbReverse {
    fn drop(&mut self) {
        let _ = adb().args(["reverse", "--remove", &self.port]).status();
    }
}
pub fn quic_server(
    addr: SocketAddr,
    cert: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
) -> io::Result<quinn::Endpoint> {
    let mut cfg =
        quinn::ServerConfig::with_single_cert(vec![cert], key).map_err(io::Error::other)?;
    cfg.migration(true);
    quinn::Endpoint::server(cfg, addr)
}
pub fn quic_client(addr: SocketAddr, cert: CertificateDer<'static>) -> io::Result<quinn::Endpoint> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert).map_err(io::Error::other)?;
    let mut cfg =
        quinn::ClientConfig::with_root_certificates(Arc::new(roots)).map_err(io::Error::other)?;
    let mut transport = quinn::TransportConfig::default();
    transport.keep_alive_interval(Some(Duration::from_secs(3)));
    cfg.transport_config(Arc::new(transport));
    let mut ep = quinn::Endpoint::client(addr)?;
    ep.set_default_client_config(cfg);
    Ok(ep)
}
pub type QuicLink = Framed<quinn::RecvStream, quinn::SendStream>;
pub async fn stream(conn: &quinn::Connection, outgoing: bool) -> io::Result<QuicLink> {
    let (tx, rx) = if outgoing {
        conn.open_bi().await
    } else {
        conn.accept_bi().await
    }
    .map_err(io::Error::other)?;
    Ok(Framed { rx, tx })
}
#[derive(Default)]
pub struct NetworkStats {
    last: u32,
    jitter: u32,
    lost: u64,
    sent: u64,
}
impl NetworkStats {
    pub fn sample(&mut self, conn: &quinn::Connection) -> (u32, u32, u16) {
        let s = conn.stats().path;
        let rtt = s.rtt.as_micros().min(u32::MAX as u128) as u32;
        if self.last != 0 {
            self.jitter = ((15 * self.jitter as u64 + rtt.abs_diff(self.last) as u64) / 16) as u32
        }
        self.last = rtt;
        let loss = s
            .lost_packets
            .saturating_sub(self.lost)
            .saturating_mul(1000)
            / s.sent_packets.saturating_sub(self.sent).max(1);
        self.lost = s.lost_packets;
        self.sent = s.sent_packets;
        (rtt, self.jitter, loss.min(1000) as u16)
    }
}
#[tokio::test]
async fn quic_loopback() {
    let id = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let local = "127.0.0.1:0".parse().unwrap();
    let cert = id.cert.der().clone();
    let host = quic_server(
        local,
        cert.clone(),
        rustls::pki_types::PrivatePkcs8KeyDer::from(id.key_pair.serialize_der()).into(),
    )
    .unwrap();
    let client = quic_client(local, cert).unwrap();
    let connect = client
        .connect(host.local_addr().unwrap(), "localhost")
        .unwrap();
    let (a, b) = tokio::join!(connect, async { host.accept().await.unwrap().await });
    let (a, b) = (a.unwrap(), b.unwrap());
    let mut tx = stream(&a, true).await.unwrap();
    tx.send(Channel::Input, b"frame").await.unwrap();
    let mut rx = stream(&b, false).await.unwrap();
    let (c, p) = rx.receive().await.unwrap();
    assert!(matches!(c, Channel::Input));
    assert_eq!(p, b"frame");
}
pub enum Socket {
    Tcp(TcpLink),
    Quic {
        ep: quinn::Endpoint,
        connection: quinn::Connection,
        link: QuicLink,
    },
}
impl Socket {
    pub fn connection(&self) -> Option<quinn::Connection> {
        match self {
            Self::Quic { connection, .. } => Some(connection.clone()),
            _ => None,
        }
    }
    pub fn migrate(&self, local: SocketAddr) -> io::Result<()> {
        match self {
            Self::Quic { ep, .. } => ep.rebind(std::net::UdpSocket::bind(local)?),
            _ => Err(io::ErrorKind::Unsupported.into()),
        }
    }
    pub async fn dial(addr: SocketAddr, certificate: Option<Vec<u8>>) -> io::Result<Self> {
        if let Some(cert) = certificate {
            let local = if addr.is_ipv4() {
                SocketAddr::from(([0; 4], 0))
            } else {
                SocketAddr::from(([0; 16], 0))
            };
            let ep = quic_client(local, cert.into())?;
            let connection = ep
                .connect(addr, "world-desktop.local")
                .map_err(io::Error::other)?
                .await
                .map_err(io::Error::other)?;
            let link = stream(&connection, true).await?;
            Ok(Self::Quic {
                ep,
                connection,
                link,
            })
        } else {
            tcp(tokio::net::TcpStream::connect(addr).await?).map(Self::Tcp)
        }
    }
}
impl Link for Socket {
    async fn send(&mut self, c: Channel, data: &[u8]) -> io::Result<()> {
        match self {
            Self::Tcp(t) => t.send(c, data).await,
            Self::Quic { link, .. } => link.send(c, data).await,
        }
    }
    async fn receive(&mut self) -> io::Result<(Channel, Vec<u8>)> {
        match self {
            Self::Tcp(t) => t.receive().await,
            Self::Quic { link, .. } => link.receive().await,
        }
    }
}
pub enum Listener {
    Tcp(tokio::net::TcpListener),
    Usb(UsbReverse),
    Quic(quinn::Endpoint),
}
impl Listener {
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        match self {
            Self::Tcp(t) => t.local_addr(),
            Self::Usb(u) => u.listener.local_addr(),
            Self::Quic(ep) => ep.local_addr(),
        }
    }
    pub async fn bind(addr: SocketAddr, kind: &str) -> io::Result<(Self, Option<Vec<u8>>)> {
        match kind {
            "usb" if addr.ip().is_loopback() => {
                Ok((Self::Usb(UsbReverse::bind(addr.port()).await?), None))
            }
            "tcp" | "bluetooth-pan" => {
                Ok((Self::Tcp(tokio::net::TcpListener::bind(addr).await?), None))
            }
            "quic" => {
                let id = rcgen::generate_simple_self_signed(vec!["world-desktop.local".into()])
                    .map_err(io::Error::other)?;
                let der = id.cert.der().clone();
                let key =
                    rustls::pki_types::PrivatePkcs8KeyDer::from(id.key_pair.serialize_der()).into();
                Ok((
                    Self::Quic(quic_server(addr, der.clone(), key)?),
                    Some(der.to_vec()),
                ))
            }
            _ => Err(io::ErrorKind::InvalidInput.into()),
        }
    }
    pub async fn accept(&self) -> io::Result<(Socket, SocketAddr)> {
        let (s, addr) = match self {
            Self::Tcp(t) => t.accept().await?,
            Self::Usb(u) => u.listener.accept().await?,
            Self::Quic(ep) => {
                let connection = ep
                    .accept()
                    .await
                    .ok_or(io::ErrorKind::BrokenPipe)?
                    .await
                    .map_err(io::Error::other)?;
                let addr = connection.remote_address();
                let link = stream(&connection, false).await?;
                return Ok((
                    Socket::Quic {
                        ep: ep.clone(),
                        connection,
                        link,
                    },
                    addr,
                ));
            }
        };
        Ok((Socket::Tcp(tcp(s)?), addr))
    }
}
