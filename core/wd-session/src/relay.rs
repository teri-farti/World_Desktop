//! Bootstrap over a pair of short-lived mailboxes. Only ephemeral Noise
//! messages and authenticated ciphertext cross the HTTP service.
use super::{Error, Error::*};
use std::time::{Duration, Instant};
use wd_crypto::{Exchange, Identity, KeyStore, Keys, SignalingCipher};
use wd_net::Mailbox;
use wd_protocol::{BlindEnvelope, DeviceId, RouteToken, Signal};
pub struct Routes {
    pub inbox: RouteToken,
    pub read: RouteToken,
    pub remote: RouteToken,
}
pub struct Rendezvous<'a> {
    mailbox: &'a Mailbox,
    routes: Routes,
    deadline: Instant,
}
impl<'a> Rendezvous<'a> {
    pub fn new(mailbox: &'a Mailbox, routes: Routes) -> Self {
        Self {
            mailbox,
            routes,
            deadline: Instant::now() + Duration::from_secs(30),
        }
    }
    fn poll(&self) -> Result<BlindEnvelope, Error> {
        while Instant::now() < self.deadline {
            if let Some(msg) = self
                .mailbox
                .receive(self.routes.inbox, self.routes.read)
                .map_err(|_| Unavailable)?
            {
                return Ok(msg);
            }
            std::thread::sleep(Duration::from_millis(80))
        }
        Err(Expired)
    }
    fn post(&self, ciphertext: Vec<u8>) -> Result<(), Error> {
        self.mailbox
            .forward(BlindEnvelope {
                destination: self.routes.remote,
                ciphertext,
            })
            .map_err(|_| Unavailable)
    }
    pub fn pair(
        &self,
        local: &Identity,
        other: DeviceId,
        initiator: bool,
        trust: &dyn KeyStore,
    ) -> Result<Keys, Error> {
        let mut h = Exchange::new(local.id, other, initiator).map_err(|_| Unauthorized)?;
        if !initiator {
            h.read(&self.poll()?.ciphertext).map_err(|_| Unauthorized)?
        }
        self.post(h.write().map_err(|_| Unauthorized)?)?;
        if initiator {
            h.read(&self.poll()?.ciphertext).map_err(|_| Unauthorized)?
        }
        let (proof, bytes) = h.prove(local).map_err(|_| Unauthorized)?;
        self.post(bytes)?;
        proof
            .verify(&self.poll()?.ciphertext)
            .and_then(|v| v.finish(trust))
            .map_err(|_| Unauthorized)
    }
    pub fn send(&self, keys: &mut Keys, signal: Signal) -> Result<(), Error> {
        self.mailbox
            .forward(
                keys.wrap(self.routes.remote, signal)
                    .map_err(|_| Unauthorized)?,
            )
            .map_err(|_| Unavailable)
    }
    pub fn read(&self, keys: &mut Keys) -> Result<Signal, Error> {
        keys.unwrap(self.poll()?).map_err(|_| Unauthorized)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use wd_crypto::{Secret, Trust, Vault};
    #[derive(Default)]
    struct Store(HashMap<String, Vec<u8>>);
    impl Vault for Store {
        fn load(&self, k: &str) -> Result<Option<Secret>, wd_crypto::Error> {
            Ok(self.0.get(k).cloned().map(Secret::new))
        }
        fn save(&mut self, k: &str, v: &[u8]) -> Result<(), wd_crypto::Error> {
            self.0.insert(k.into(), v.into());
            Ok(())
        }
    }
    #[test]
    fn encrypted_candidates_roundtrip_over_http() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let listener = rt
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let addr = listener.local_addr().unwrap();
        rt.spawn(async move { axum::serve(listener, wd_signaling::router()).await.unwrap() });
        let mail = Mailbox::new(&format!("http://{addr}")).unwrap();
        let (a, ar) = mail.register().unwrap();
        let (b, br) = mail.register().unwrap();
        let x = Identity::generate();
        let y = Identity::generate();
        let mut trust = Trust(Store::default());
        for d in [&x, &y] {
            trust.approve(d.id, None, d.public()).unwrap()
        }
        std::thread::scope(|s| {
            let host = s.spawn(|| {
                let r = Rendezvous::new(
                    &mail,
                    Routes {
                        inbox: a,
                        read: ar,
                        remote: b,
                    },
                );
                let mut k = r.pair(&x, y.id, false, &trust).unwrap();
                assert_eq!(r.read(&mut k).unwrap(), Signal::Wake([5; 6]));
                r.send(&mut k, Signal::Quic(vec![1, 2, 3])).unwrap()
            });
            let r = Rendezvous::new(
                &mail,
                Routes {
                    inbox: b,
                    read: br,
                    remote: a,
                },
            );
            let mut k = r.pair(&y, x.id, true, &trust).unwrap();
            r.send(&mut k, Signal::Wake([5; 6])).unwrap();
            assert_eq!(r.read(&mut k).unwrap(), Signal::Quic(vec![1, 2, 3]));
            host.join().unwrap()
        });
    }
}
