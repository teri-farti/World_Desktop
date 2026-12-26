//! Typed commands for a host-only, ACL-restricted named pipe.
pub enum Command {
    CreateDisplay { width: u32, height: u32, hz: u16 },
    CreateAudioEndpoint { display: u64 },
    RemoveDisplay { display: u64 },
}
pub trait DriverClient {
    fn request(&mut self, command: Command) -> std::io::Result<u64>;
}
