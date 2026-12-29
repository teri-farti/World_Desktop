#[derive(Debug, Clone, Copy)]
pub enum Check {
    Software,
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
    Check::Software,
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
impl Check {
    /// Keep raw failures for strict checks. The ordinary report separates
    /// optional hardware from failures of the bundled codecs.
    pub fn describe(self, status: &Status) -> String {
        use Check::*;
        if let Status::Missing(detail) = status {
            if matches!(
                self,
                Nvenc
                    | Amf
                    | Qsv
                    | VaApi
                    | VirtualDisplay
                    | TabletDisplay
                    | GuestSeat
                    | VirtualAudio
                    | Microphone
                    | GamepadBackend
                    | Uinput
                    | ProcessLoopback
            ) {
                return format!("{self:?} Optional({detail:?})");
            }
        }
        format!("{self:?} {status:?}")
    }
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
fn probe_result<T>(r: std::io::Result<T>, name: &str) -> Status {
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
    let configured = std::env::var("WD_STUN_URI").ok();
    let server = stun.map(str::trim).filter(|s| !s.is_empty()).or(configured
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty()));
    let result = match server {
        Some("off") => return Status::Inconclusive("Проверка STUN отключена".into()),
        Some(uri) => stun::discover(uri),
        None => stun::automatic(),
    };
    match result {
        Ok(stun::Nat::Open) => {
            Status::Available("Открытый адрес. Попробуйте прямое соединение".into())
        }
        Ok(stun::Nat::FullCone) => {
            Status::Available("Full Cone NAT. Попробуйте прямое соединение".into())
        }
        Ok(stun::Nat::Symmetric) => Status::Available(
            "Адрес или порт зависит от сервера. Может потребоваться ретранслятор".into(),
        ),
        Ok(stun::Nat::Unknown) => {
            Status::Inconclusive("STUN доступен. Точный тип NAT определить не удалось".into())
        }
        Err(e) => Status::Inconclusive(format!("Не удалось проверить NAT через STUN ({e})")),
    }
}
impl Probe for System {
    fn inspect(&self, check: Check) -> Status {
        use Check::*;
        match check {
            Software if cfg!(any(windows, target_os="linux")) => codec(Backend::Software),
            Nvenc if cfg!(any(windows, target_os="linux")) => codec(Backend::Nvenc),
            Qsv if cfg!(any(windows, target_os="linux")) => codec(Backend::Qsv),
            Amf if cfg!(windows) => codec(Backend::Amf),
            VaApi if cfg!(target_os="linux") => codec(Backend::VaApi),
            MediaCodec if cfg!(target_os="android") => result(check_command("dumpsys",&["media.codec"]),"Android MediaCodec"),
            VirtualDisplay if cfg!(windows) => result(powershell(CHECK_PNP),"Indirect/virtual PnP display adapter (name match)"),
            VirtualDisplay if cfg!(target_os="linux") => result(check_command("pw-cli",&["info","0"])&&check_command("gamescope",&["--version"]),"PipeWire and gamescope"),
            #[cfg(windows)]
            TabletDisplay => match std::env::var_os("WD_VDD_CLI").map(std::path::PathBuf::from) {
                Some(p) => result(p.is_absolute() && p.is_file(), "WD_VDD_CLI absolute path (requires a live test)"),
                None => probe_result(wd_workspace::probe_parsec(), "Parsec VDD control interface (requires a live test)"),
            },
            #[cfg(target_os="linux")]
            TabletDisplay => result(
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
            AudioCodec=>probe_result(wd_audio::self_test(),"Opus 48 kHz mono/stereo/5.1/7.1, 2.5/5/10 ms, PLC"),
            AudioDevices=>probe_result(wd_audio::Device::open(wd_audio::Port::Speakers,2).and_then(|mut d|d.tick()),"48 kHz stereo output"),
            #[cfg(windows)]
            ProcessLoopback=>probe_result(wd_audio::Device::open(wd_audio::Port::Process(std::process::id()),2).and_then(|mut d|d.tick()),"WASAPI Application Loopback"),
            #[cfg(windows)]
            Microphone=>probe_result(wd_audio::probe_endpoint(true),"Active WASAPI microphone endpoint"),
            #[cfg(windows)]
            VirtualAudio=>probe_result(wd_audio::Cable::reserve().and_then(|bus|{
                let mut sink=wd_audio::Device::open(bus.capture(),2)?;
                let mut mic=wd_audio::Device::open(bus.inject(),1)?;
                sink.tick()?;
                mic.tick()
            }),"Free virtual output + virtual microphone"),
            #[cfg(target_os="linux")]
            PipeWire=>result(check_command("pw-cli",&["info","0"]) && check_command("pw-cat",&["--version"]) && check_command("pw-dump",&[]),"PipeWire graph, pw-cat and node enumeration"),
            #[cfg(target_os="linux")]
            ProcessLoopback=>result(check_command("pw-dump",&[])||check_command("pactl",&["-f","json","list","sink-inputs"]),"PipeWire/PulseAudio stream enumeration"),
            #[cfg(target_os="linux")]
            VirtualAudio=>probe_result(wd_audio::VirtualMic::create(&format!("{:016x}",rand::random::<u64>())),"Create and release null sink + remapped microphone"),
            #[cfg(target_os="linux")]
            Microphone=>result(check_command("wpctl",&["get-volume","@DEFAULT_AUDIO_SOURCE@"])||check_command("pactl",&["get-source-volume","@DEFAULT_SOURCE@"]),"PipeWire/PulseAudio microphone endpoint"),
            #[cfg(target_os="android")]
            Microphone=>probe_result(wd_audio::Device::open(wd_audio::Port::Microphone,1),"AAudio input with RECORD_AUDIO"),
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
        .map(|(c, s)| c.describe(&s))
        .collect()
}
#[test]
fn failed_runtime_checks_remain_errors() {
    let failure = Status::Missing("failed".into());
    for check in [Check::Software, Check::AudioCodec, Check::AudioDevices] {
        assert!(check.describe(&failure).contains(" Missing("));
    }
    for check in [Check::Qsv, Check::TabletDisplay, Check::VirtualAudio] {
        assert!(check.describe(&failure).contains(" Optional("));
    }
}
#[test]
fn audio_diagnostics_distinguish_endpoint_failures() {
    assert!(matches!(
        System::default().inspect(Check::AudioCodec),
        Status::Available(_)
    ));
    assert!(
        matches!(probe_result::<()>(Err(std::io::ErrorKind::PermissionDenied.into()),"mic"),Status::Missing(s) if s.contains("mic"))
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
fn explicit_stun_settings_do_not_fall_back_to_public_servers() {
    assert!(matches!(
        nat_status(Some(" off ")),
        Status::Inconclusive(msg) if msg.contains("отключена")
    ));
    assert!(matches!(
        nat_status(Some("invalid-without-port")),
        Status::Inconclusive(msg) if msg.contains("Не удалось")
    ));
}
