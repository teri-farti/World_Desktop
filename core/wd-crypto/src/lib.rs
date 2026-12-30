//! Endpoint secrets never enter the signaling service.
use std::time::Duration;
use wd_protocol::{BlindEnvelope, DeviceId, Fingerprint, RouteToken, Signal};
mod contacts;
pub use contacts::{Contact, SavedAccess};
mod noise;
mod pin;
mod vault;
pub use noise::*;
pub use pin::*;
pub use vault::*;

#[derive(Debug, PartialEq, Eq)]
pub enum PinStatus {
    FirstContact,
    Match,
    Changed { previous: Fingerprint },
}
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Unavailable,
    Untrusted,
    Authentication,
    Replay,
    RetryAfter(Duration),
}
pub trait KeyStore {
    fn generate_device(&mut self) -> Result<DeviceId, Error>;
    fn check_pin(&self, id: DeviceId, ed25519: Fingerprint) -> Result<PinStatus, Error>;
    fn confirm_pin(
        &mut self,
        id: DeviceId,
        expected_old: Option<Fingerprint>,
        new: Fingerprint,
    ) -> Result<(), Error>;
}
pub trait SessionCipher {
    fn seal(&mut self, sequence: u64, plaintext: &[u8]) -> Result<Vec<u8>, Error>;
    fn open(&mut self, sequence: u64, ciphertext: &[u8]) -> Result<Vec<u8>, Error>;
}
pub trait SignalingCipher {
    fn wrap(&mut self, to: RouteToken, signal: Signal) -> Result<BlindEnvelope, Error>;
    fn unwrap(&mut self, envelope: BlindEnvelope) -> Result<Signal, Error>;
}
pub trait PinLimiter {
    fn admit(&mut self, source: std::net::IpAddr) -> Result<(), Error>;
    fn failed(&mut self, source: std::net::IpAddr) -> Duration;
}
pub fn random<const N: usize>() -> [u8; N] {
    use rand::RngCore;
    let mut bytes = [0; N];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes
}
#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Memory(std::collections::HashMap<String, Vec<u8>>);
    impl Vault for Memory {
        fn load(&self, k: &str) -> Result<Option<Secret>, Error> {
            Ok(self.0.get(k).cloned().map(Secret::new))
        }
        fn save(&mut self, k: &str, v: &[u8]) -> Result<(), Error> {
            self.0.insert(k.into(), v.into());
            Ok(())
        }
    }
    #[test]
    fn only_pinned_own_devices_keep_access_across_restarts() {
        use wd_protocol::Tier;
        let mut trust = Trust(Memory::default());
        let d = Identity::generate();
        let id = d.id;
        let fp = fingerprint(&d.public());
        let access = SavedAccess {
            device: id,
            fingerprint: fp,
            monitor: "panel".into(),
            address: "127.0.0.1:7777".parse().unwrap(),
            permissions: wd_protocol::Permissions {
                keyboard: true,
                mouse: true,
                wake: true,
                ..Default::default()
            },
            auto_control: true,
            wake_target: Some([2, 1, 2, 3, 4, 5]),
        };
        assert_eq!(
            trust.save_access(id, Some(access.clone())),
            Err(Error::Untrusted)
        );
        trust.approve(id, None, d.public()).unwrap();
        trust.remember(id, "phone".into(), Tier::Friend).unwrap();
        assert_eq!(
            trust.save_access(id, Some(access.clone())),
            Err(Error::Untrusted)
        );
        let own = trust.remember(id, "phone".into(), Tier::OwnDevice).unwrap();
        let mut v2 = b"WD2".to_vec();
        v2.extend(
            wd_protocol::encode(&Some((
                id,
                fp,
                "panel",
                access.address,
                &access.permissions,
                true,
            )))
            .unwrap(),
        );
        trust
            .0
            .save(&format!("own-access-v1-{}", hex::encode(id.0)), &v2)
            .unwrap();
        let restored = trust.saved_access(&own).unwrap().unwrap();
        assert!(restored.auto_control && restored.wake_target.is_none());
        let mut invalid = access.clone();
        invalid.wake_target = Some([255; 6]);
        assert_eq!(trust.save_access(id, Some(invalid)), Err(Error::Untrusted));
        let legacy = wd_protocol::encode(&Some((
            id,
            fp,
            "panel",
            access.address,
            &access.permissions,
        )))
        .unwrap();
        trust
            .0
            .save(&format!("own-access-v1-{}", hex::encode(id.0)), &legacy)
            .unwrap();
        let previous = trust.saved_access(&own).unwrap().unwrap();
        assert!(
            !previous.auto_control && !previous.permissions.keyboard && !previous.permissions.mouse
        );
        trust.save_access(id, Some(access.clone())).unwrap();
        let mut trust = Trust(trust.0);
        assert_eq!(trust.saved_access(&own).unwrap(), Some(access.clone()));
        trust
            .remember(id, "phone".into(), Tier::CloseFriend)
            .unwrap();
        trust.remember(id, "phone".into(), Tier::OwnDevice).unwrap();
        assert_eq!(trust.saved_access(&own).unwrap(), None);
        trust.save_access(id, Some(access.clone())).unwrap();
        trust.forget(id).unwrap();
        assert_eq!(trust.saved_access(&own).unwrap(), None);
        trust.remember(id, "phone".into(), Tier::OwnDevice).unwrap();
        trust.save_access(id, Some(access)).unwrap();
        trust
            .approve(id, Some(fp), Identity::generate().public())
            .unwrap();
        assert_eq!(trust.saved_access(&own).unwrap(), None);
    }
    fn pair(a: &Identity, b: &Identity) -> (Verified, Verified) {
        let mut x = Exchange::new(a.id, b.id, true).unwrap();
        let mut y = Exchange::new(b.id, a.id, false).unwrap();
        y.read(&x.write().unwrap()).unwrap();
        x.read(&y.write().unwrap()).unwrap();
        let (x, p) = x.prove(a).unwrap();
        let (y, q) = y.prove(b).unwrap();
        (x.verify(&q).unwrap(), y.verify(&p).unwrap())
    }
    #[test]
    fn audio_permits_reordering_but_rejects_replays_and_corruption() {
        let a = Identity::generate();
        let b = Identity::generate();
        let mut trust = Trust(Memory::default());
        for d in [&a, &b] {
            trust.approve(d.id, None, d.public()).unwrap();
        }
        let (x, y) = pair(&a, &b);
        let (_, mut tx) = x.finish(&trust).unwrap().take_audio().unwrap();
        let (_, mut rx) = y.finish(&trust).unwrap().take_audio().unwrap();
        let first = tx.send(b"one").unwrap();
        let second = tx.send(b"two").unwrap();
        let mut invalid = second.clone();
        invalid[8] ^= 1;
        assert!(rx.receive(&invalid).is_err());
        assert_eq!(rx.receive(&second).unwrap(), b"two");
        assert_eq!(rx.receive(&first).unwrap(), b"one");
        assert!(matches!(rx.receive(&first), Err(Error::Replay)));
        let old = tx.send(b"late").unwrap();
        for _ in 0..64 {
            rx.receive(&tx.send(b"pcm").unwrap()).unwrap();
        }
        assert!(matches!(rx.receive(&old), Err(Error::Replay)));
    }
    #[test]
    fn malformed_vault_records_do_not_replace_identity_or_trust() {
        let mut trust = Trust(Memory::default());
        let peer = Identity::generate();
        for size in [0, 1, 31, 33, 63, 64, 65] {
            let bytes = vec![0; size];
            trust
                .0
                .save(&format!("peer-{}", hex::encode(peer.id.0)), &bytes)
                .unwrap();
            assert_eq!(trust.pinned(peer.id), Err(Error::Unavailable));
            if size != 64 {
                trust.0.save("identity", &bytes).unwrap();
                assert!(matches!(trust.identity(), Err(Error::Unavailable)));
                assert_eq!(trust.0 .0["identity"], bytes);
            }
        }
    }
    #[test]
    fn reconnect_uses_fresh_control_and_media_sessions() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let mut t = Trust(Memory::default());
        for device in [&a, &b] {
            t.approve(device.id, None, device.public()).unwrap();
        }
        let open = || {
            let (x, y) = pair(&a, &b);
            (x.finish(&t).unwrap(), y.finish(&t).unwrap())
        };
        let (mut first, _) = open();
        let (mut next, mut peer) = open();
        for (old, new, remote) in [
            (&mut first.control, &mut next.control, &mut peer.control),
            (&mut first.media, &mut next.media, &mut peer.media),
        ] {
            let a = old.send(b"frame").unwrap();
            let b = new.send(b"frame").unwrap();
            assert_ne!(a, b);
            assert!(remote.receive(&a).is_err());
            assert_eq!(remote.receive(&b).unwrap(), b"frame");
        }
    }
    #[test]
    fn tofu_blocks_unknown_changed_and_stale_approval() {
        let mut t = Trust(Memory::default());
        let a = t.identity().unwrap();
        let mut b = Identity::generate();
        assert_eq!(a.id, t.identity().unwrap().id);
        assert!(matches!(pair(&a, &b).0.finish(&t), Err(Error::Untrusted)));
        t.approve(b.id, None, b.public()).unwrap();
        let old = fingerprint(&b.public());
        b.key = Identity::generate().key;
        assert!(matches!(pair(&a, &b).0.finish(&t), Err(Error::Untrusted)));
        assert!(t.approve(b.id, None, b.public()).is_err());
        t.approve(b.id, Some(old), b.public()).unwrap();
        assert!(pair(&a, &b).0.finish(&t).is_ok());
    }
    #[test]
    fn roster_survives_restart_but_never_key_replacement() {
        use wd_protocol::Tier;
        let mut trust = Trust(Memory::default());
        let a = Identity::generate();
        let b = Identity::generate();
        assert!(trust.remember(a.id, "Alice".into(), Tier::Friend).is_err());
        trust.approve(a.id, None, a.public()).unwrap();
        trust.approve(b.id, None, b.public()).unwrap();
        trust
            .remember(a.id, "Alice".into(), Tier::CloseFriend)
            .unwrap();
        trust.remember(b.id, "Alice".into(), Tier::Friend).unwrap();
        let mut reopened = Trust(trust.0);
        assert_eq!(reopened.contacts().unwrap().len(), 2);
        let old = fingerprint(&a.public());
        let new = Identity::generate().public();
        reopened.approve(a.id, Some(old), new).unwrap();
        assert!(reopened.contact(a.id).unwrap().is_none());
        reopened
            .approve(a.id, Some(fingerprint(&new)), a.public())
            .unwrap();
        assert!(reopened.contact(a.id).unwrap().is_none());
        assert_eq!(reopened.contact(b.id).unwrap().unwrap().tier, Tier::Friend);
        reopened.forget(b.id).unwrap();
        assert!(reopened.contacts().unwrap().is_empty());
        assert_eq!(
            reopened.pinned(b.id).unwrap(),
            Some(fingerprint(&b.public()))
        );
    }
    #[test]
    fn opaque_bound_replay_protected_envelopes() {
        let mut t = Trust(Memory::default());
        let a = Identity::generate();
        let b = Identity::generate();
        for d in [&a, &b] {
            t.approve(d.id, None, d.public()).unwrap()
        }
        let (x, y) = pair(&a, &b);
        let mut x = x.finish(&t).unwrap();
        let mut y = y.finish(&t).unwrap();
        let s = Signal::Ice(b"secret endpoint".to_vec());
        let e = x.wrap(RouteToken(random()), s.clone()).unwrap();
        assert!(!e.ciphertext.windows(6).any(|w| w == b"secret"));
        let mut bad = e.clone();
        bad.destination.0[0] ^= 1;
        assert!(y.unwrap(bad).is_err());
        assert_eq!(y.unwrap(e.clone()).unwrap(), s);
        assert_eq!(y.unwrap(e.clone()), Err(Error::Replay));
        assert!(pair(&a, &b).1.finish(&t).unwrap().unwrap(e).is_err());
        let data = x.control.send(b"hi").unwrap();
        assert!(y.media.receive(&data).is_err());
        assert_eq!(y.control.receive(&data).unwrap(), b"hi");
    }
}
#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
pub use android::SystemVault;
