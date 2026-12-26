//! Host-local records only. Deliberately separate from wire types.
use wd_protocol::{DeviceId, Fingerprint, Permissions, SessionId, WorkspaceId};
pub enum Event {
    Connected,
    Disconnected,
    Used(Permissions),
    File { name: String, bytes: u64 },
    Launched(String),
    WindowTitle(String),
    Site(String),
}
pub struct Record {
    pub at_unix_ms: u64,
    pub session: SessionId,
    pub peer: DeviceId,
    pub fingerprint: Fingerprint,
    pub workspace: Option<WorkspaceId>,
    pub event: Event,
}
pub struct Entry {
    pub index: u64,
    pub previous: [u8; 32],
    pub digest: [u8; 32],
    pub record: Record,
}
pub trait LocalJournal {
    fn append(&mut self, record: Record) -> std::io::Result<[u8; 32]>;
    fn verify(&self, trusted_head: [u8; 32]) -> std::io::Result<()>;
    fn read(&self, index: u64) -> std::io::Result<Option<Entry>>;
}
