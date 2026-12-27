#[derive(Debug, Clone, Copy)]
pub enum Check {
    Nvenc,
    Amf,
    Qsv,
    VaApi,
    MediaCodec,
    VirtualDisplay,
    TabletDisplay,
    GuestSeat,
    AudioDevices,
    AudioCodec,
    ProcessLoopback,
    PipeWire,
    VirtualAudio,
    Microphone,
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
    Check::TabletDisplay,
    Check::GuestSeat,
    Check::AudioDevices,
    Check::AudioCodec,
    Check::ProcessLoopback,
    Check::PipeWire,
    Check::VirtualAudio,
    Check::Microphone,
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
const CHECK_PNP: &str = concat!(
    "if (!(Get-PnpDevice -Class Display -PresentOnly | Where-Object { ",
    "$_.Status -eq 'OK' -and $_.FriendlyName -match ",
    "'Indirect Display|Virtual Display|IddCx|WorldDesktop' })) {exit 1}"
);
fn audio_result<T>(r: std::io::Result<T>, name: &str) -> Status {
    match r {
        Ok(_) => Status::Available(name.into()),
        Err(e) => Status::Missing(format!("{name} ({e})")),
    }
}
fn powershell(script: &str) -> bool {
    check_command(
        "powershell.exe",
        &["-NoProfile", "-NonInteractive", "-Command", script],
    )
}
fn nat_status(stun: Option<&str>) -> Status {
    let Some(server) = stun else {
        return Status::Inconclusive("set WD_STUN_URI or --stun HOST:PORT".into());
    };
    match stun::discover(server) {
        Ok(stun::Nat::Open) => Status::Available("Open mapping, try direct P2P".into()),
        Ok(stun::Nat::FullCone) => Status::Available("Full Cone, try direct P2P".into()),
        Ok(stun::Nat::Symmetric) => Status::Available("Symmetric mapping, prefer relay".into()),
        Ok(stun::Nat::Unknown) => {
            Status::Inconclusive("filtering unknown, keep relay available".into())
        }
        Err(e) => Status::Inconclusive(format!("STUN {e}, keep relay available")),
    }
}
impl Probe for System {
    fn inspect(&self, check: Check) -> Status {
        use Check::*;
        match check {
            Nvenc => codec(Backend::Nvenc),
            Qsv => codec(Backend::Qsv),
            Amf if cfg!(windows) => codec(Backend::Amf),
            VaApi if cfg!(target_os="linux") => codec(Backend::VaApi),
            MediaCodec if cfg!(target_os="android") => result(check_command("dumpsys",&["media.codec"]),"Android MediaCodec"),
            VirtualDisplay if cfg!(windows) => result(powershell(CHECK_PNP),"Indirect/virtual PnP display adapter (name match)"),
            VirtualDisplay if cfg!(target_os="linux") => result(check_command("pw-cli",&["info","0"])&&check_command("gamescope",&["--version"]),"PipeWire and gamescope"),
            TabletDisplay if cfg!(windows) => {
                let cli=std::env::var_os("WD_VDD_CLI").map(std::path::PathBuf::from);
                result(cli.is_some_and(|p|p.is_absolute()&&p.is_file()),"WD_VDD_CLI absolute path (driver compatibility requires a live test)")
            }
            TabletDisplay if cfg!(target_os="linux") => result(
                check_command("swaymsg",&["-r","-t","get_outputs"])&&check_command("grim",&["-h"]),
                "Sway IPC and grim"),
            GuestSeat if cfg!(target_os="linux") => result(
                check_command("systemd-run",&["--version"]) &&
                check_command("/usr/bin/python3",&["-I","-c","from Xlib.ext import xtest"]) &&
                ["dbus-daemon","pipewire","pipewire-pulse","wireplumber","pactl","pacat"]
                    .iter().all(|tool|std::path::Path::new("/usr/bin").join(tool).is_file()) &&
                check_command("gst-inspect-1.0",&["ximagesrc"]) &&
                check_command("gamescope",&["--version"]),
                "systemd-run, Python XTEST, GStreamer ximagesrc, gamescope, private PipeWire graph tools (UID and permissions require a live test)"),
            AudioCodec=>audio_result(wd_audio::self_test(),"Opus 48 kHz mono/stereo/5.1/7.1, 2.5/5/10 ms, PLC"),
            AudioDevices=>audio_result(wd_audio::Device::open(wd_audio::Port::Speakers,2).and_then(|mut d|d.tick()),"48 kHz stereo output"),
            #[cfg(windows)]
            ProcessLoopback=>audio_result(wd_audio::Device::open(wd_audio::Port::Process(std::process::id()),2).and_then(|mut d|d.tick()),"WASAPI Application Loopback"),
            #[cfg(windows)]
            Microphone=>audio_result(wd_audio::probe_endpoint(true),"Active WASAPI microphone endpoint"),
            #[cfg(windows)]
            VirtualAudio=>audio_result(wd_audio::Cable::reserve().and_then(|bus|{
                let mut sink=wd_audio::Device::open(bus.capture(),2)?;
                let mut mic=wd_audio::Device::open(bus.inject(),1)?;
                sink.tick()?;
                mic.tick()
            }),"WD_AUDIO_DEVICES free sink + virtual microphone"),
            #[cfg(target_os="linux")]
            PipeWire=>result(check_command("pw-cli",&["info","0"]) && check_command("pw-cat",&["--version"]) && check_command("pw-dump",&[]),"PipeWire graph, pw-cat and node enumeration"),
            #[cfg(target_os="linux")]
            ProcessLoopback=>result(check_command("pw-dump",&[])||check_command("pactl",&["-f","json","list","sink-inputs"]),"PipeWire/PulseAudio stream enumeration"),
            #[cfg(target_os="linux")]
            VirtualAudio=>audio_result(wd_audio::VirtualMic::create(&format!("{:016x}",rand::random::<u64>())),"Create and release null sink + remapped microphone"),
            #[cfg(target_os="linux")]
            Microphone=>result(check_command("wpctl",&["get-volume","@DEFAULT_AUDIO_SOURCE@"])||check_command("pactl",&["get-source-volume","@DEFAULT_SOURCE@"]),"PipeWire/PulseAudio microphone endpoint"),
            #[cfg(target_os="android")]
            Microphone=>audio_result(wd_audio::Device::open(wd_audio::Port::Microphone,1),"AAudio input with RECORD_AUDIO"),
            Uinput|GamepadBackend if cfg!(target_os="linux") => result(std::fs::OpenOptions::new().write(true).open("/dev/uinput").is_ok(),"writable /dev/uinput"),
            GamepadBackend if cfg!(windows) => result(check_command("sc.exe",&["query","ViGEmBus"]),"ViGEmBus service (retired, archived 2023-11-02)"),
            NatType => nat_status(self.stun.as_deref()),
            _ => Status::Unsupported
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
fn audio_diagnostics_distinguish_endpoint_failures() {
    assert!(matches!(
        System::default().inspect(Check::AudioCodec),
        Status::Available(_)
    ));
    assert!(
        matches!(audio_result::<()>(Err(std::io::ErrorKind::PermissionDenied.into()),"mic"),Status::Missing(s) if s.contains("mic"))
    );
    assert_eq!(
        CHECKS
            .iter()
            .filter(|v| matches!(
                v,
                Check::Microphone
                    | Check::AudioCodec
                    | Check::AudioDevices
                    | Check::VirtualAudio
                    | Check::PipeWire
                    | Check::ProcessLoopback
            ))
            .count(),
        6
    );
}
#[test]
fn no_unrequested_external_probe() {
    assert!(matches!(
        System::default().inspect(Check::NatType),
        Status::Inconclusive(_)
    ));
}
