#[derive(Debug, Clone, Copy)]
pub enum Check {
    Nvenc,
    Amf,
    Qsv,
    VaApi,
    MediaCodec,
    VirtualDisplay,
    AudioDevices,
    Uinput,
    GamepadBackend,
    NatType,
}
pub const CHECKS: &[Check] = &[
    Check::Nvenc,
    Check::Amf,
    Check::Qsv,
    Check::VaApi,
    Check::MediaCodec,
    Check::VirtualDisplay,
    Check::AudioDevices,
    Check::Uinput,
    Check::GamepadBackend,
    Check::NatType,
];
#[derive(Debug)]
pub enum Status {
    Available(String),
    Missing(String),
    Unsupported,
    NotProbed,
}
pub trait Probe {
    fn inspect(&self, check: Check) -> Status;
}
pub struct Pending;
impl Probe for Pending {
    fn inspect(&self, _: Check) -> Status {
        Status::NotProbed
    }
}
pub fn report(probe: &dyn Probe) -> Vec<(Check, Status)> {
    CHECKS.iter().map(|&c| (c, probe.inspect(c))).collect()
}
