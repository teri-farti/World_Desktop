//! One reader per byte stream. Never cancel a partially read frame on a tick.
use super::{
    transport::{read_record, write_record, Framed},
    Channel, Link, Socket,
};
use std::io;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::{mpsc, oneshot},
    task::JoinHandle,
};
type Record = (Channel, Vec<u8>);
struct Write {
    view: Option<Vec<u8>>,
    record: Record,
    ack: oneshot::Sender<io::Result<()>>,
}
pub struct Mux {
    endpoint: Option<quinn::Endpoint>,
    tx: mpsc::Sender<Write>,
    rx: mpsc::Receiver<Record>,
    tasks: Vec<JoinHandle<()>>,
}
impl Drop for Mux {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort()
        }
    }
}
pub struct AudioSocket {
    quic: Option<quinn::Connection>,
    commands: mpsc::Sender<Vec<u8>>,
    events: mpsc::Receiver<Vec<u8>>,
    tx: mpsc::Sender<Vec<u8>>,
    rx: mpsc::Receiver<Vec<u8>>,
}
impl AudioSocket {
    pub fn send(&self, bytes: Vec<u8>, media: bool) -> io::Result<()> {
        if bytes.len() > 1500 || bytes.first() != Some(&u8::from(media)) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if !media {
            return self
                .commands
                .try_send(bytes)
                .map_err(|_| io::ErrorKind::BrokenPipe.into());
        }
        if let Some(q) = &self.quic {
            return q.send_datagram(bytes.into()).map_err(io::Error::other);
        }
        match self.tx.try_send(bytes) {
            Err(mpsc::error::TrySendError::Full(_)) => Ok(()),
            r => r.map_err(|_| io::ErrorKind::BrokenPipe.into()),
        }
    }
    pub fn poll(&mut self) -> io::Result<Option<Vec<u8>>> {
        match self.events.try_recv() {
            Ok(command) => return Ok(Some(command)),
            Err(mpsc::error::TryRecvError::Disconnected) => {
                return Err(io::ErrorKind::BrokenPipe.into())
            }
            Err(mpsc::error::TryRecvError::Empty) => {}
        }
        match self.rx.try_recv() {
            Ok(v) => Ok(Some(v)),
            Err(mpsc::error::TryRecvError::Empty) => Ok(None),
            Err(_) => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }
}
impl Socket {
    pub fn multiplex(self) -> (Mux, AudioSocket) {
        match self {
            Socket::Tcp(link) => start(link, None, None),
            Socket::Quic {
                ep,
                connection,
                link,
            } => start(link, Some(ep), Some(connection)),
        }
    }
}
fn start<R: AsyncRead + Send + Unpin + 'static, W: AsyncWrite + Send + Unpin + 'static>(
    Framed { mut rx, mut tx }: Framed<R, W>,
    endpoint: Option<quinn::Endpoint>,
    quic: Option<quinn::Connection>,
) -> (Mux, AudioSocket) {
    let (main_in, main_rx) = mpsc::channel(4);
    let (main_tx, mut main_out) = mpsc::channel::<Write>(2);
    let (commands, mut command_out) = mpsc::channel::<Vec<u8>>(16);
    let (command_in, events) = mpsc::channel(16);
    let (audio_in, audio_rx) = mpsc::channel(64);
    let (audio_tx, mut audio_out) = mpsc::channel::<Vec<u8>>(16);
    let mut tasks = vec![];
    if let Some(q) = quic.clone() {
        let sender = audio_in.clone();
        tasks.push(tokio::spawn(async move {
            while let Ok(bytes) = q.read_datagram().await {
                if bytes.len() <= 1500 && bytes.first() == Some(&1) {
                    let _ = sender.try_send(bytes.to_vec());
                }
            }
        }));
    }
    tasks.push(tokio::spawn(async move {
        while let Ok((c, data)) = read_record(&mut rx).await {
            if matches!(c, Channel::Audio) {
                // A slow device must not interrupt the video/control reader.
                if data.first() == Some(&1) {
                    let _ = audio_in.try_send(data);
                } else if command_in.try_send(data).is_err() && !command_in.is_closed() {
                    break;
                }
            } else if main_in.send((c, data)).await.is_err() {
                break;
            }
        }
    }));
    tasks.push(tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                // A full media queue must never swallow PTT release.
                Some(bytes) = command_out.recv() => {
                    if write_record(&mut tx, Channel::Audio, &bytes).await.is_err() { break }
                }
                // Drain ready Opus packets before starting a large TCP record.
                // Both audio queues are bounded, so continuous capture cannot
                // build an unbounded backlog.
                Some(bytes) = audio_out.recv() => {
                    if write_record(&mut tx, Channel::Audio, &bytes).await.is_err() { break }
                }
                item = main_out.recv() => {
                    let Some(Write { view, record: (c, bytes), ack }) = item else { break };
                    let result = async {
                        if let Some(header) = view {
                            write_record(&mut tx, Channel::ReliableControl, &header).await?;
                        }
                        write_record(&mut tx, c, &bytes).await
                    }.await;
                    let failed = result.is_err();
                    let _ = ack.send(result);
                    if failed { break }
                }
            }
        }
    }));
    (
        Mux {
            endpoint,
            tx: main_tx,
            rx: main_rx,
            tasks,
        },
        AudioSocket {
            commands,
            events,
            quic,
            tx: audio_tx,
            rx: audio_rx,
        },
    )
}
impl Mux {
    /// One queue slot and one completion for both encrypted records. Ownership
    /// passes to the writer, leaving the receive half available for input.
    pub fn queue_view(
        &mut self,
        view: Vec<u8>,
        video: Vec<u8>,
    ) -> io::Result<oneshot::Receiver<io::Result<()>>> {
        let (ack, done) = oneshot::channel();
        self.tx
            .try_send(Write {
                view: Some(view),
                record: (Channel::Video, video),
                ack,
            })
            .map_err(|e| match e {
                mpsc::error::TrySendError::Full(_) => io::ErrorKind::WouldBlock,
                mpsc::error::TrySendError::Closed(_) => io::ErrorKind::BrokenPipe,
            })?;
        Ok(done)
    }

    pub fn migrate(&self, local: std::net::SocketAddr) -> io::Result<()> {
        self.endpoint
            .as_ref()
            .ok_or(io::ErrorKind::Unsupported)?
            .rebind(std::net::UdpSocket::bind(local)?)
    }
}
impl Link for Mux {
    async fn send(&mut self, c: Channel, data: &[u8]) -> io::Result<()> {
        let (ack, rx) = oneshot::channel();
        self.tx
            .send(Write {
                view: None,
                record: (c, data.to_vec()),
                ack,
            })
            .await
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        rx.await.map_err(|_| io::ErrorKind::BrokenPipe)?
    }
    async fn receive(&mut self) -> io::Result<Record> {
        self.rx
            .recv()
            .await
            .ok_or(io::ErrorKind::UnexpectedEof.into())
    }
}

#[tokio::test]
async fn tcp_audio_pressure_preserves_video_and_mute() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (tx, rx) = tokio::join!(
        tokio::net::TcpStream::connect(listener.local_addr().unwrap()),
        listener.accept()
    );
    let mut sender = crate::tcp(tx.unwrap()).unwrap();
    let (mut viewer, mut sound) = Socket::Tcp(crate::tcp(rx.unwrap().0).unwrap()).multiplex();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        for seq in 0..100u8 {
            sender.send(Channel::Audio, &[1, seq]).await.unwrap();
        }
        sender.send(Channel::Audio, &[0, 42]).await.unwrap();
        sender.send(Channel::Video, &[17; 4096]).await.unwrap();
        let (c, data) = viewer.receive().await.unwrap();
        assert!(matches!(c, Channel::Video));
        assert_eq!(data, [17; 4096]);
        assert_eq!(sound.poll().unwrap(), Some(vec![0, 42]));
        assert_eq!(sound.poll().unwrap(), Some(vec![1, 0]));
        for seq in 0..100u8 {
            sound.send(vec![1, seq], true).unwrap();
        }
        sound.send(vec![0, 3], false).unwrap();
        loop {
            let (c, data) = sender.receive().await.unwrap();
            assert!(matches!(c, Channel::Audio));
            if data[0] == 0 {
                assert_eq!(data, [0, 3]);
                break;
            }
        }
    })
    .await
    .unwrap();
}
