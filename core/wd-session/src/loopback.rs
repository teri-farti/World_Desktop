// Used by app/tool/screenshots.dart. The only capture source is a frame
// rendered by Flutter. No system vault, hardware or LAN access.
use super::*;
use std::fs;
use wd_capture::{Capture, Frame, Pixels};
use wd_codec::{Backend, Ffmpeg};
use wd_protocol::{Chroma, Codec, VideoProfile};

struct Surface(Vec<u8>, u64);
impl Capture for Surface {
    type Surface = Pixels;
    type Error = io::Error;
    fn start(&mut self, _: Target) -> io::Result<()> {
        Ok(())
    }
    fn next_frame(&mut self) -> io::Result<Frame<Pixels>> {
        let start = Instant::now();
        self.1 += 1;
        let mut bgra = self.0.clone();
        for p in bgra.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        Ok(Frame {
            sequence: self.1,
            start,
            ready: Instant::now(),
            surface: Pixels {
                width: 1280,
                height: 800,
                bgra,
            },
        })
    }
    fn stop(&mut self) {}
}

#[tokio::test]
async fn paired_and_pin_over_loopback() {
    let (a, b) = (Identity::generate(), Identity::generate());
    let mut trust = Trust(Store::default());
    for d in [&a, &b] {
        trust.approve(d.id, None, d.public()).unwrap();
    }
    let tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (tx, rx) = tokio::join!(
        tokio::net::TcpStream::connect(tcp.local_addr().unwrap()),
        tcp.accept()
    );
    let (socket, addr) = rx.unwrap();
    let (client, server) = tokio::join!(
        connect(
            wd_net::tcp(tx.unwrap()).unwrap(),
            &a,
            b.id,
            true,
            &trust,
            |_| {}
        ),
        connect(
            wd_net::tcp(socket).unwrap(),
            &b,
            a.id,
            false,
            &trust,
            |_| {}
        )
    );
    let (mut client, mut server) = (client.unwrap(), server.unwrap());
    let temp = tempfile::tempdir().unwrap();
    let journal = wd_audit::Journal::open(temp.path().join("log"), Store::default()).unwrap();
    let mut host = Host::new(
        b.id,
        HostPin::new(b"123456").unwrap(),
        Pads::default(),
        journal,
    );
    let scope = Scope {
        target: Target::Window(7),
        permissions: Permissions {
            pointer: true,
            annotate: true,
            ..Default::default()
        },
    };
    host.allow_pin(Some(scope.clone())).unwrap();
    client
        .send(&Message::Pin(b"123456".to_vec()))
        .await
        .unwrap();
    let Message::Pin(pin) = server.read().await.unwrap() else {
        panic!()
    };
    let id = host
        .accept(&server.keys, addr.ip(), Credential::Pin(&pin))
        .unwrap();
    assert_eq!(host.current(id).unwrap().tier, Tier::GuestById);
    if let Some(dir) = std::env::var_os("WD_SCREENSHOT_DIR") {
        stream(&mut client, &mut server, std::path::Path::new(&dir)).await;
    }
    host.terminate(id);
    client.send(&Message::Paired).await.unwrap();
    assert!(matches!(server.read().await, Ok(Message::Paired)));
    assert_eq!(
        host.accept(&server.keys, addr.ip(), Credential::Paired),
        Err(Unauthorized)
    );
    host.allow(
        a.id,
        server.keys.fingerprint(),
        Tier::CloseFriend,
        scope.clone(),
    );
    let id = host
        .accept(&server.keys, addr.ip(), Credential::Paired)
        .unwrap();
    assert_eq!(host.current(id).unwrap().scope, scope);
    host.remove(a.id);
    assert!(host.current(id).is_err());
}

async fn stream<L: Link>(client: &mut Peer<L>, server: &mut Peer<L>, dir: &std::path::Path) {
    let rgba = fs::read(dir.join("surface.rgba")).unwrap();
    assert_eq!(rgba.len(), 1280 * 800 * 4);
    let profile = VideoProfile {
        width: 1280,
        height: 800,
        fps: 60,
        max_kbps: 18000,
        codec: Codec::H264,
        adaptive: true,
    };
    let codec = || Ffmpeg::new(Backend::Software, profile.clone(), Chroma::Yuv420).unwrap();
    let mut pipeline = Pipeline {
        source: Surface(rgba, 0),
        codec: codec(),
        abr: wd_net::Abr::new(profile.clone()).unwrap(),
    };
    let mut decoder = codec();
    let mut history = vec![];
    let mut previous = Instant::now();
    let mut last = 0u32;
    let interval = Duration::from_secs_f64(1.0 / profile.fps as f64);
    let mut next = Instant::now();
    for n in 0..14 {
        tokio::time::sleep_until(next.into()).await;
        next = Instant::now() + interval;
        let ping = Instant::now();
        client.send(&Message::Ping(n)).await.unwrap();
        assert!(matches!(server.read().await, Ok(Message::Ping(_))));
        server.send(&Message::Pong(n)).await.unwrap();
        assert!(matches!(client.read().await, Ok(Message::Pong(_))));
        let rtt = micros(ping.elapsed());
        let (unit, stats) = pipeline.next_unit((rtt, last.abs_diff(rtt), 0)).unwrap();
        last = rtt;
        server
            .send(&Message::Stats(stats, profile.clone(), Chroma::Yuv420))
            .await
            .unwrap();
        let (sent, received) = tokio::join!(server.video(&unit), async {
            let Message::Stats(mut timing, _, _) = client.read().await.unwrap() else {
                panic!()
            };
            let frame = client.frame().await.unwrap();
            let mut output = None;
            present(&mut decoder, frame, &mut timing, |pixels| {
                output = Some(pixels);
                Ok(1)
            })
            .unwrap();
            if n == 13 {
                fs::write(dir.join("frame.bgra"), output.unwrap().bgra).unwrap();
            }
            timing
        });
        sent.unwrap();
        if n > 0 {
            history.push(previous.elapsed().as_secs_f64() * 1000.);
        }
        previous = Instant::now();
        if n == 13 {
            let data = serde_json::json!({"telemetry":received, "history":history,
                "profile":profile, "encoder":"Software", "decoder":"CPU", "loss":0});
            fs::write(dir.join("temp.json"), data.to_string()).unwrap();
            fs::rename(dir.join("temp.json"), dir.join("sample.json")).unwrap();
        }
    }
    tokio::time::timeout(Duration::from_secs(60), async {
        while !dir.join("done").exists() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
}
