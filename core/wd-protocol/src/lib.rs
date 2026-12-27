//! V2 endpoint schema. Signaling sees only BlindEnvelope.
use serde::{Deserialize, Serialize};

pub const VERSION: u16 = 2;
pub const MAX_CONTROL_BYTES: usize = 65536;
pub const MIN_ENVELOPE_BYTES: usize = 25;
pub fn wire_config() -> impl bincode::config::Config {
    bincode::config::standard().with_limit::<MAX_CONTROL_BYTES>()
}

macro_rules! id {
    ($name:ident,$size:literal) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub struct $name(pub [u8; $size]);
    };
}
id!(DeviceId, 32);
id!(SessionId, 16);
id!(WorkspaceId, 16);
id!(InviteId, 32);
id!(RouteToken, 32);
id!(Fingerprint, 32);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlindEnvelope {
    pub destination: RouteToken,
    pub ciphertext: Vec<u8>,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Tier {
    OwnDevice,
    CloseFriend,
    Friend,
    GuestById,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Target {
    Game(u64),
    Physical(u64),
    Window(u64),
    Workspace(WorkspaceId),
    VirtualDisplay(u64),
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub target: Target,
    pub permissions: Permissions,
}
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Permissions {
    pub keyboard: bool,
    pub mouse: bool,
    pub stylus: bool,
    pub gyro: bool,
    pub gamepad: bool,
    pub pointer: bool,
    pub annotate: bool,
    pub request_control: bool,
    pub clipboard_text: bool,
    pub clipboard_images: bool,
    pub files: bool,
    pub drag_drop: bool,
    pub audio: bool,
    pub microphone: bool,
    pub launch_app: bool,
    pub transfer_window: bool,
    pub wake: bool,
    pub power: bool,
    pub bypass_input_guard: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OneTimeInvite {
    pub id: InviteId,
    pub expires_unix_ms: u64,
    pub scope: Scope,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Spectator {
    Pointer { x: f32, y: f32 },
    Mark { x: f32, y: f32, ttl_ms: u32 },
    RequestControl,
    GrantControl(DeviceId),
    RevokeControl,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AbrReason {
    Stable,
    PacketLoss,
    RttSpike,
    Jitter,
    EncoderOverload,
    Recovery,
    UserLimit,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Telemetry {
    pub frame: u64,
    pub capture_us: u32,
    pub encode_us: u32,
    pub rtt_us: u32,
    pub jitter_us: u32,
    pub decode_us: u32,
    pub render_us: u32,
    pub bitrate_kbps: u32,
    pub reason: AbrReason,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Codec {
    H264,
    Hevc,
    Av1,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoProfile {
    pub width: u32,
    pub height: u32,
    pub fps: u16,
    pub codec: Codec,
    pub max_kbps: u32,
    pub adaptive: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AudioProfile {
    pub frame_us: u16,
    pub opus_kbps: u16,
    pub sample_rate_hz: u32,
    pub channels: u8,
    pub aec: bool,
    pub rnnoise: bool,
    pub ptt: bool,
}
impl Default for AudioProfile {
    fn default() -> Self {
        Self {
            frame_us: 5000,
            opus_kbps: 128,
            sample_rate_hz: 48000,
            channels: 2,
            aec: true,
            rnnoise: true,
            ptt: true,
        }
    }
}
impl AudioProfile {
    pub fn validate(&self) -> std::io::Result<()> {
        if self.sample_rate_hz != 48000
            || !matches!(self.frame_us, 2500 | 5000 | 10000)
            || !matches!(self.channels, 1 | 2 | 6 | 8)
            || !(16..=512).contains(&self.opus_kbps)
        {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        Ok(())
    }
    pub fn samples(&self) -> usize {
        self.frame_us as usize * 48 / 1000
    }
    pub fn voice(&self) -> Self {
        Self {
            channels: 1,
            opus_kbps: 24,
            ..self.clone()
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GyroTarget {
    DualShock4,
    RelativeMouse,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GyroProfile {
    pub target: GyroTarget,
    pub sensitivity: f32,
    pub smoothing: f32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StylusProfile {
    pub pressure_gain: f32,
    pub tilt: bool,
    pub hover: bool,
    pub palm_rejection: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputProfile {
    pub layout: String,
    pub relative_mouse: bool,
    pub gyro: Option<GyroProfile>,
    pub stylus: Option<StylusProfile>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TabletLink {
    UsbAdbReverse,
    Bluetooth,
    Lan,
    Internet,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Signal {
    Ice(Vec<u8>),
    Quic(Vec<u8>),
    Wake([u8; 6]),
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Control {
    Configure {
        video: VideoProfile,
        audio: AudioProfile,
        input: InputProfile,
    },
    Observe(Spectator),
    Stats(Telemetry),
    Redeem(InviteId),
    Disconnect,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Packet {
    pub version: u16,
    pub session: SessionId,
    pub sequence: u64,
    pub body: Control,
}

pub fn encode<T: Serialize>(message: &T) -> std::io::Result<Vec<u8>> {
    let bytes =
        bincode::serde::encode_to_vec(message, wire_config()).map_err(std::io::Error::other)?;
    if bytes.len() > MAX_CONTROL_BYTES {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    Ok(bytes)
}
pub fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> std::io::Result<T> {
    if bytes.len() > MAX_CONTROL_BYTES {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let (value, n) =
        bincode::serde::decode_from_slice(bytes, wire_config()).map_err(std::io::Error::other)?;
    if n != bytes.len() {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(value)
}
pub fn decode_control(bytes: &[u8], session: SessionId, next: u64) -> std::io::Result<Control> {
    let p: Packet = decode(bytes)?;
    if p.version != VERSION || p.session != session || p.sequence != next {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(p.body)
}
impl VideoProfile {
    pub fn validate(&self) -> std::io::Result<()> {
        if !(64..=8192).contains(&self.width)
            || !(64..=8192).contains(&self.height)
            || !self.width.is_multiple_of(2)
            || !self.height.is_multiple_of(2)
            || !(30..=240).contains(&self.fps)
            || !(128..=500_000).contains(&self.max_kbps)
        {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Chroma {
    Yuv420,
    Yuv444,
}
impl Telemetry {
    pub fn milliseconds(&self) -> [f64; 6] {
        [
            self.capture_us,
            self.encode_us,
            self.rtt_us,
            self.jitter_us,
            self.decode_us,
            self.render_us,
        ]
        .map(|us| us as f64 / 1000.)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn oversized_control_is_rejected() {
        let signal = Signal::Ice(vec![0; MAX_CONTROL_BYTES + 1]);
        let encoded = bincode::serde::encode_to_vec(signal, bincode::config::standard()).unwrap();
        let decoded = bincode::serde::decode_from_slice::<Signal, _>(&encoded, wire_config());
        assert!(decoded.is_err());
    }

    #[test]
    fn v2_round_trip() {
        let data = bincode::serde::encode_to_vec(
            Packet {
                version: VERSION,
                session: SessionId([1; 16]),
                sequence: 42,
                body: Control::Observe(Spectator::RequestControl),
            },
            wire_config(),
        )
        .unwrap();
        let (packet, n): (Packet, usize) =
            bincode::serde::decode_from_slice(&data, wire_config()).unwrap();
        assert_eq!(n, data.len());
        assert!(matches!(
            packet.body,
            Control::Observe(Spectator::RequestControl)
        ));
        assert_eq!(packet.sequence, 42);
    }

    #[test]
    fn reject_stale_session_wrong_version_and_trailing_bytes() {
        let id = SessionId([1; 16]);
        let mut p = Packet {
            version: VERSION,
            session: id,
            sequence: 7,
            body: Control::Disconnect,
        };
        let mut buf = encode(&p).unwrap();
        assert!(decode_control(&buf, id, 7).is_ok());
        assert!(decode_control(&buf, id, 8).is_err());
        assert!(decode_control(&buf, SessionId([2; 16]), 7).is_err());
        buf.push(0);
        assert!(decode_control(&buf, id, 7).is_err());
        p.version += 1;
        assert!(decode_control(&encode(&p).unwrap(), id, 7).is_err());
    }
}
