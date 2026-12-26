use std::time::Duration;
use wd_protocol::{BlindEnvelope, DeviceId, Fingerprint, RouteToken, Signal};

pub enum Store {
    WindowsCredentialManager,
    LinuxSecretService,
    AndroidKeystore,
}
pub enum PinStatus {
    FirstContact,
    Match,
    Changed { previous: Fingerprint },
}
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
pub struct SignedHello {
    pub device: DeviceId,
    pub ed25519: [u8; 32],
    pub ephemeral_x25519: [u8; 32],
    pub signature: [u8; 64],
}
/// Consume the ephemeral secret once. Authenticate the full transcript and pinned identity.
pub trait Handshake: Sized {
    type Keys: SessionCipher;
    fn hello(&self) -> SignedHello;
    fn finish(self, peer: SignedHello, trust: &dyn KeyStore) -> Result<Self::Keys, Error>;
}
pub trait SessionCipher {
    fn seal(&mut self, sequence: u64, plaintext: &[u8]) -> Result<Vec<u8>, Error>;
    fn open(&mut self, sequence: u64, ciphertext: &[u8]) -> Result<Vec<u8>, Error>;
}
pub trait SignalingCipher {
    fn wrap(&mut self, to: RouteToken, signal: Signal) -> Result<BlindEnvelope, Error>;
    fn unwrap(&mut self, envelope: BlindEnvelope) -> Result<Signal, Error>;
}
/// Host must enforce exponential backoff per source and globally.
pub trait PinLimiter {
    fn admit(&mut self, source: std::net::IpAddr) -> Result<(), Error>;
    fn failed(&mut self, source: std::net::IpAddr) -> Duration;
}
