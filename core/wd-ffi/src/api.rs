#[cfg_attr(feature = "bridge", flutter_rust_bridge::frb(sync))]
pub fn protocol_version() -> u16 {
    wd_protocol::VERSION
}
pub fn diagnostics() -> Vec<String> {
    wd_doctor::report(&wd_doctor::Pending)
        .into_iter()
        .map(|(check, status)| format!("{check:?}: {status:?}"))
        .collect()
}
pub fn disconnect(_session_id: String) -> Result<(), String> {
    Err("Session manager unavailable".into())
}
