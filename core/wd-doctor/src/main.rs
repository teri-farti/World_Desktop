fn main() -> std::process::ExitCode {
    let mut stun = std::env::var("WD_STUN_URI").ok();
    let mut strict = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--stun" if args.len() > 0 => stun = args.next(),
            "--strict" => strict = true,
            _ => {
                println!("wd-doctor [--stun HOST:PORT] [--strict]");
                return if arg == "--help" {
                    std::process::ExitCode::SUCCESS
                } else {
                    2.into()
                };
            }
        }
    }
    let mut failed = false;
    for (c, s) in wd_doctor::report(&wd_doctor::System { stun }) {
        println!("{c:?} {s:?}");
        failed |= matches!(
            s,
            wd_doctor::Status::Missing(_) | wd_doctor::Status::Inconclusive(_)
        );
    }
    (u8::from(failed && strict)).into()
}
