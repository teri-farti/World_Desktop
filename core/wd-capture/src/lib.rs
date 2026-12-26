use std::time::Instant;
use wd_protocol::Target;
#[cfg(feature = "android")]
pub mod android;
#[cfg(feature = "linux")]
pub mod linux;
#[cfg(feature = "windows")]
pub mod windows;
/// Surface owns a platform lease until downstream GPU work completes.
pub struct Frame<Surface> {
    pub sequence: u64,
    pub start: Instant,
    pub ready: Instant,
    pub surface: Surface,
}
pub trait Capture {
    type Surface;
    type Error;
    fn start(&mut self, source: Target) -> Result<(), Self::Error>;
    fn next_frame(&mut self) -> Result<Frame<Self::Surface>, Self::Error>;
    fn stop(&mut self);
}
