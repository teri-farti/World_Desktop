use wd_protocol::{AbrReason, RouteToken, Telemetry};
pub enum Transport {
    Quic,
    WebRtc { stun: String, turn: Option<String> },
    UsbAdbReverse { port: u16 },
    Bluetooth,
}
pub enum Channel {
    ReliableControl,
    Video,
    Audio,
    Input,
}
#[allow(async_fn_in_trait)]
pub trait Link {
    async fn send(&mut self, channel: Channel, sealed: &[u8]) -> std::io::Result<()>;
    async fn receive(&mut self) -> std::io::Result<(Channel, Vec<u8>)>;
}
pub struct Decision {
    pub kbps: u32,
    pub reason: AbrReason,
}
pub trait AdaptiveBitrate {
    fn update(&mut self, sample: &Telemetry, loss_per_mille: u16) -> Decision;
}
pub enum WakeTarget {
    Lan([u8; 6]),
    Relay { agent: RouteToken, sealed: Vec<u8> },
}
pub trait WakeOnLan {
    fn wake(&self, target: WakeTarget) -> std::io::Result<()>;
}
