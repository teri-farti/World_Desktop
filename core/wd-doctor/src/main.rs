fn main() -> std::process::ExitCode {
    let mut stun = std::env::var("WD_STUN_URI").ok();
    let mut strict = false;
    let mut runtime = false;
    let mut virtual_audio = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--stun" if args.len() > 0 => stun = args.next(),
            "--strict" => strict = true,
            "--check-runtime" if !virtual_audio => runtime = true,
            "--check-virtual-audio" if !runtime => virtual_audio = true,
            _ => {
                println!("wd-doctor [--stun HOST:PORT] [--strict] [--check-runtime | --check-virtual-audio]");
                return if arg == "--help" {
                    std::process::ExitCode::SUCCESS
                } else {
                    2.into()
                };
            }
        }
    }
    let mut failed = false;
    let system = wd_doctor::System { stun };
    let checks = if runtime {
        &[wd_doctor::Check::Software, wd_doctor::Check::AudioCodec][..]
    } else if virtual_audio {
        &[wd_doctor::Check::VirtualAudio][..]
    } else {
        wd_doctor::CHECKS
    };
    for &c in checks {
        let s = wd_doctor::Probe::inspect(&system, c);
        if strict || virtual_audio {
            println!("{c:?} {s:?}");
        } else if !matches!(s, wd_doctor::Status::Unsupported) {
            println!("{}", c.describe(&s));
        }
        if (runtime || virtual_audio) && !matches!(s, wd_doctor::Status::Available(_)) {
            return std::process::ExitCode::FAILURE;
        }
        failed |= matches!(
            s,
            wd_doctor::Status::Missing(_) | wd_doctor::Status::Inconclusive(_)
        );
    }
    (u8::from(failed && strict)).into()
}
