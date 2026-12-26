#[cfg(feature = "service")]
#[tokio::main]
async fn main() -> std::process::ExitCode {
    unavailable()
}

#[cfg(not(feature = "service"))]
fn main() -> std::process::ExitCode {
    unavailable()
}

fn unavailable() -> std::process::ExitCode {
    eprintln!("wd-signaling: service pending, no sockets opened");
    std::process::ExitCode::FAILURE
}
