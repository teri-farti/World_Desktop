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
    Inconclusive(String),
}
pub trait Probe {
    fn inspect(&self, check: Check) -> Status;
}
pub fn report(probe: &dyn Probe) -> Vec<(Check, Status)> {
    CHECKS.iter().map(|&c| (c, probe.inspect(c))).collect()
}

pub mod stun;
use std::process::Command;
use wd_codec::Backend;
#[derive(Default)]
pub struct System {
    pub stun: Option<String>,
}
fn check_command(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .output()
        .is_ok_and(|o| o.status.success())
}
fn result(ok: bool, msg: &str) -> Status {
    if ok {
        Status::Available(msg.into())
    } else {
        Status::Missing(msg.into())
    }
}
fn codec(b: Backend) -> Status {
    let (enc, dec) = wd_codec::probe(b);
    let s = format!("H.264 encode={enc} decode={dec} (FFmpeg)");
    if enc && dec {
        Status::Available(s)
    } else {
        Status::Missing(s)
    }
}
impl Probe for System {
    fn inspect(&self, check: Check) -> Status {
        use Check::*;
        match check{
            Nvenc=>codec(Backend::Nvenc),
            Qsv=>codec(Backend::Qsv),
            Amf if cfg!(windows)=>codec(Backend::Amf),
            VaApi if cfg!(target_os="linux")=>codec(Backend::VaApi),
            MediaCodec if cfg!(target_os="android")=>result(check_command("dumpsys",&["media.codec"]),"Android MediaCodec"),
            VirtualDisplay if cfg!(windows)=>result(check_command("powershell.exe",&["-NoProfile","-NonInteractive","-Command","if (!(Get-PnpDevice -Class Display -PresentOnly | Where-Object { $_.Status -eq 'OK' -and $_.FriendlyName -match 'Indirect Display|Virtual Display|IddCx|WorldDesktop' })) {exit 1}"]),"Indirect/virtual PnP display adapter (name match)"),
            VirtualDisplay if cfg!(target_os="linux")=>result(check_command("pw-cli",&["info","0"])&&check_command("gamescope",&["--version"]),"PipeWire and gamescope"),
            AudioDevices if cfg!(windows)=>result(check_command("powershell.exe",&["-NoProfile","-NonInteractive","-Command","if (!(Get-PnpDevice -Class AudioEndpoint -PresentOnly -Status OK)){exit 1}"]),"active audio endpoint"),
            AudioDevices if cfg!(target_os="linux")=>result(check_command("wpctl",&["get-volume","@DEFAULT_AUDIO_SINK@"]),"PipeWire default sink"),
            Uinput|GamepadBackend if cfg!(target_os="linux")=>result(std::fs::OpenOptions::new().write(true).open("/dev/uinput").is_ok(),"writable /dev/uinput"),
            GamepadBackend if cfg!(windows)=>result(check_command("sc.exe",&["query","ViGEmBus"]),"ViGEmBus service (retired, archived 2023-11-02)"),
            NatType=>{
                let Some(server)=&self.stun else{return Status::Inconclusive("set WD_STUN_URI or --stun HOST:PORT".into())};
                match stun::discover(server){
                    Ok(stun::Nat::Open)=>Status::Available("Open mapping, try direct P2P".into()),
                    Ok(stun::Nat::FullCone)=>Status::Available("Full Cone, try direct P2P".into()),
                    Ok(stun::Nat::Symmetric)=>Status::Available("Symmetric mapping, prefer relay".into()),
                    Ok(stun::Nat::Unknown)=>Status::Inconclusive("filtering unknown, keep relay available".into()),
                    Err(e)=>Status::Inconclusive(format!("STUN {e}, keep relay available"))
                }
            },
            _=>Status::Unsupported
        }
    }
}
pub fn diagnostics(stun: Option<String>) -> Vec<String> {
    report(&System { stun })
        .into_iter()
        .map(|(c, s)| format!("{c:?} {s:?}"))
        .collect()
}
#[test]
fn no_unrequested_external_probe() {
    assert!(matches!(
        System::default().inspect(Check::NatType),
        Status::Inconclusive(_)
    ));
}
