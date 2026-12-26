fn main() -> std::process::ExitCode {
    for (check, status) in wd_doctor::report(&wd_doctor::Pending) {
        println!("{check:?}: {status:?}");
    }
    eprintln!("Preflight incomplete: platform probes are pending.");
    std::process::ExitCode::from(2)
}
