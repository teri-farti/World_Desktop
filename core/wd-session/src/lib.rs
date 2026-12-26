use std::time::{Duration, Instant};
use wd_protocol::{DeviceId, InviteId, OneTimeInvite, Permissions, Scope, SessionId, Tier};
#[derive(Debug, Clone, serde::Serialize)]
pub struct Session {
    pub id: SessionId,
    pub host: DeviceId,
    pub client: DeviceId,
    pub tier: Tier,
    pub scope: Scope,
    pub expires_unix_ms: Option<u64>,
    pub slot: Option<wd_input::Slot>,
}
#[derive(Debug, PartialEq)]
pub enum Error {
    Expired,
    AlreadyUsed,
    Unauthorized,
    Unavailable,
}
pub trait Invitations {
    fn issue(&mut self, invite: OneTimeInvite) -> Result<(), Error>;
    /// Atomic host-side check and consume. Carry expiry into the session.
    fn redeem(&mut self, id: InviteId, client: DeviceId) -> Result<Session, Error>;
    fn revoke(&mut self, id: InviteId);
}
pub trait SessionManager {
    fn start(&mut self, session: Session) -> Result<(), Error>;
    fn active(&self, device: DeviceId) -> Vec<SessionId>;
    /// Release inputs immediately, retain only suspended resources during grace.
    fn lost(&mut self, id: SessionId, grace: Duration);
    fn watchdog(&mut self, now: Instant, unix_ms: u64);
    fn terminate(&mut self, id: SessionId);
}
#[derive(Clone, Copy)]
pub enum Transfer {
    Text,
    Image,
    File,
    DragDrop,
}
/// Applied after scope and endpoint isolation checks.
pub fn transfer_allowed(p: &Permissions, t: Transfer) -> bool {
    match t {
        Transfer::Text => p.clipboard_text,
        Transfer::Image => p.clipboard_images,
        Transfer::File => p.files,
        Transfer::DragDrop => p.files && p.drag_drop,
    }
}
#[test]
fn isolated_grants() {
    let mut p = Permissions::default();
    for kind in [
        Transfer::Text,
        Transfer::Image,
        Transfer::File,
        Transfer::DragDrop,
    ] {
        assert!(!transfer_allowed(&p, kind));
    }
    p.clipboard_text = true;
    p.drag_drop = true;
    assert!(transfer_allowed(&p, Transfer::Text));
    assert!(!transfer_allowed(&p, Transfer::Image));
    assert!(!transfer_allowed(&p, Transfer::DragDrop));
    p.files = true;
    assert!(transfer_allowed(&p, Transfer::DragDrop));
}

/// Platform composition root. Each session gets isolated media and input state.
pub trait Runtime {
    type Cipher: wd_crypto::SessionCipher;
    type Journal: wd_audit::LocalJournal;
    type Network: wd_net::Link;
    type Seats: wd_workspace::WorkspaceManager;
    type Capture: wd_capture::Capture;
    type Codec: wd_codec::VideoCodec<Surface = <Self::Capture as wd_capture::Capture>::Surface>;
    type Audio: wd_audio::AudioMixer;
}
mod connection;
mod host;
pub use connection::*;
pub use host::*;
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
pub mod relay;
