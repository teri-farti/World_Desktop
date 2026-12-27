//! Real-time edges only move PCM through bounded SPSC rings.
mod codec;
mod device;
pub use device::*;
#[cfg(windows)]
mod windows;
#[cfg(target_os = "linux")]
pub use platform::{SeatBus, VirtualMic, WindowWatch};
#[cfg(windows)]
pub use windows::*;
mod mixer;
pub use mixer::*;
pub type Reference = rtrb::Consumer<f32>;
#[cfg(any(windows, target_os = "android"))]
#[path = "native.rs"]
mod platform;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
mod playout;
mod voice;
pub use codec::*;
pub use playout::*;
pub use voice::Voice;
pub trait AudioMixer {
    fn mix(&mut self, output: &mut [f32]);
}
