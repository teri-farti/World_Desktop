use wd_protocol::{TabletLink, VideoProfile, WorkspaceId};
pub enum DisplayBackend {
    IddCx,
    HeadlessWayland,
    Gamescope,
}
pub enum GuestSandbox {
    WindowsRestrictedUser { sid: String },
    LinuxNamespace { uid: u32, slice: String },
}
pub struct Seat {
    pub id: WorkspaceId,
    pub display: u64,
    pub audio_bus: u64,
    pub input_bus: u64,
}
pub trait WorkspaceManager {
    type Error;
    fn create_display(
        &mut self,
        backend: DisplayBackend,
        profile: VideoProfile,
    ) -> Result<u64, Self::Error>;
    fn create_isolated(&mut self, display: u64, sandbox: GuestSandbox)
        -> Result<Seat, Self::Error>;
    fn launch(&mut self, seat: WorkspaceId, approved_app: u64) -> Result<(), Self::Error>;
    fn move_active_window(&mut self, from: u64, to: u64) -> Result<(), Self::Error>;
    fn tablet(&mut self, display: u64, link: TabletLink, pen: bool) -> Result<(), Self::Error>;
    fn destroy(&mut self, seat: WorkspaceId) -> Result<(), Self::Error>;
}
#[cfg(feature = "windows")]
#[path = "../../../drivers/windows-vdd/ipc.rs"]
pub mod ipc;
