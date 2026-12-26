use std::time::Instant;
use wd_protocol::Target;
#[cfg(target_os = "android")]
pub mod android;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(windows)]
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
#[derive(Clone, Debug)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}
impl Pixels {
    pub fn valid(&self) -> bool {
        (1..=8192).contains(&self.width)
            && (1..=8192).contains(&self.height)
            && self.bgra.len() == (self.width * self.height * 4) as usize
    }
}
#[cfg(target_os = "linux")]
pub use linux::Desktop;
#[cfg(windows)]
pub use windows::Desktop;
