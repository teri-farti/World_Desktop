use crate::engine::*;
#[cfg(feature = "bridge")]
use crate::frb_generated::StreamSink;
use serde_json::json;
use std::time::Duration;
use wd_audit::LocalJournal;
use wd_protocol::*;
use wd_session::Message;

#[cfg_attr(feature = "bridge", flutter_rust_bridge::frb(sync))]
pub fn protocol_version() -> u16 {
    VERSION
}
pub fn diagnostics() -> Vec<String> {
    wd_doctor::diagnostics(std::env::var("WD_STUN_URI").ok())
}
#[cfg(feature = "bridge")]
pub fn events(sink: StreamSink<String>) -> Result<(), String> {
    SINKS.lock().map_err(error)?.push(sink);
    changed();
    Ok(())
}
pub fn device() -> Result<String, String> {
    let d = identity()?;
    Ok(json!({"id":hex::encode(d.id.0),"public_key":hex::encode(d.public()),"fingerprint":hex::encode(wd_crypto::fingerprint(&d.public()).0)}).to_string())
}
pub fn pinned_key(device_id: String) -> Result<Option<String>, String> {
    Ok(TRUST
        .lock()
        .map_err(error)?
        .pinned(DeviceId(bytes(&device_id)?))
        .map_err(error)?
        .map(|fp| hex::encode(fp.0)))
}
pub fn confirm_key(
    device_id: String,
    previous: Option<String>,
    public_key: String,
) -> Result<(), String> {
    let id = DeviceId(bytes(&device_id)?);
    let old = previous.as_deref().map(bytes).transpose()?.map(Fingerprint);
    let mut trust = TRUST.lock().map_err(error)?;
    trust.approve(id, old, bytes(&public_key)?).map_err(error)?;
    if old.is_some() {
        revoke_device(id)?
    }
    Ok(())
}
pub fn start_host(audit_path: String, pin: String) -> Result<(), String> {
    start(audit_path, pin)
}
pub fn stop_all() {
    stop()
}
fn access_tier(label: &str) -> Result<Tier, String> {
    match label {
        "OwnDevice" => Ok(Tier::OwnDevice),
        "CloseFriend" => Ok(Tier::CloseFriend),
        "Friend" => Ok(Tier::Friend),
        _ => Err("Invalid tier".into()),
    }
}
/// Local account labels never enter the signaling service.
pub fn remember_peer(device_id: String, account: String, tier: String) -> Result<(), String> {
    let id = DeviceId(bytes(&device_id)?);
    let mut trust = TRUST.lock().map_err(error)?;
    trust
        .remember(id, account, access_tier(&tier)?)
        .map_err(error)?;
    revoke_device(id)
}
pub fn accounts() -> Result<String, String> {
    let entries = TRUST.lock().map_err(error)?.contacts().map_err(error)?;
    let records: Vec<_> = entries
        .iter()
        .map(|c| {
            json!({
                "account": c.account,
                "device_id": hex::encode(c.device.0),
                "fingerprint": hex::encode(c.fingerprint.0),
                "tier": c.tier
            })
        })
        .collect();
    Ok(json!(records).to_string())
}
/// Apply the saved device group to a freshly selected target.
pub fn authorize_peer(device_id: String, scope: String) -> Result<(), String> {
    let id = DeviceId(bytes(&device_id)?);
    let trust = TRUST.lock().map_err(error)?;
    let c = trust.contact(id).map_err(error)?.ok_or("Unknown contact")?;
    host(|h| {
        h.allow(
            id,
            c.fingerprint,
            c.tier,
            serde_json::from_str(&scope).map_err(error)?,
        );
        Ok(())
    })?;
    changed();
    Ok(())
}
pub fn set_peer(device_id: String, tier: String, scope: String) -> Result<(), String> {
    let id = DeviceId(bytes(&device_id)?);
    let tier = access_tier(&tier)?;
    let scope = serde_json::from_str(&scope).map_err(error)?;
    let mut trust = TRUST.lock().map_err(error)?;
    let account = trust
        .contact(id)
        .map_err(error)?
        .map(|c| c.account)
        .unwrap_or_else(|| hex::encode(id.0));
    host(|h| {
        let c = trust.remember(id, account, tier).map_err(error)?;
        h.allow(id, c.fingerprint, tier, scope);
        Ok(())
    })?;
    changed();
    Ok(())
}
pub fn set_pin_scope(scope: Option<String>) -> Result<(), String> {
    host(|h| {
        h.allow_pin(
            scope
                .as_deref()
                .map(serde_json::from_str)
                .transpose()
                .map_err(error)?,
        )
        .map_err(error)
    })?;
    changed();
    Ok(())
}
pub fn invite(scope: String, ttl_seconds: u32) -> Result<String, String> {
    host(|h| {
        Ok(hex::encode(
            h.invite(
                serde_json::from_str(&scope).map_err(error)?,
                Duration::from_secs(ttl_seconds as u64),
            )
            .map_err(error)?
            .0,
        ))
    })
}
pub fn revoke(code: String) -> Result<(), String> {
    host(|h| {
        h.revoke(InviteId(bytes(&code)?));
        Ok(())
    })?;
    changed();
    Ok(())
}
pub fn listen_once(
    address: String,
    transport: String,
    expected_device: String,
    video: String,
) -> Result<String, String> {
    listen(
        address,
        transport,
        DeviceId(bytes(&expected_device)?),
        StreamConfig::from_json(&video)?,
    )
}
pub fn connect(
    address: String,
    certificate: Option<String>,
    expected_host: String,
    method: String,
    credential: String,
) -> Result<String, String> {
    let msg = match method.as_str() {
        "pin" => Message::Pin(credential.into_bytes()),
        "invite" => Message::Invite(InviteId(bytes(&credential)?)),
        "resume" => Message::Resume(SessionId(bytes(&credential)?)),
        "paired" => Message::Paired,
        _ => return Err("Invalid login method".into()),
    };
    dial(address, certificate, DeviceId(bytes(&expected_host)?), msg)
}
pub fn disconnect(session_id: String) -> Result<(), String> {
    close(SessionId(bytes(&session_id)?))
}
pub fn migrate_network(session_id: String, local_address: String) -> Result<(), String> {
    migrate(SessionId(bytes(&session_id)?), local_address)
}
pub fn request_frame(session_id: String, idr: bool) -> Result<(), String> {
    send(
        SessionId(bytes(&session_id)?),
        if idr {
            Message::RequestIdr
        } else {
            Message::NextFrame
        },
    )
}
/// Desktop fallback when no native texture plugin is registered. A frame can
/// be taken once and only while it is the latest frame of this session.
pub fn take_frame(session_id: String, frame: u64) -> Result<Vec<u8>, String> {
    frame_bytes(SessionId(bytes(&session_id)?), frame)
}
/// Call after the Flutter view presents the corresponding BGRA frame.
pub fn frame_presented(session_id: String, frame: u64) -> Result<(), String> {
    presented(SessionId(bytes(&session_id)?), frame)
}
pub fn send_input(session_id: String, input: String) -> Result<(), String> {
    send(
        SessionId(bytes(&session_id)?),
        Message::Input(serde_json::from_str(&input).map_err(error)?),
    )
}
pub fn spectator(session_id: String, overlay: String) -> Result<(), String> {
    send(
        SessionId(bytes(&session_id)?),
        Message::Overlay(serde_json::from_str(&overlay).map_err(error)?),
    )
}
pub fn send_clipboard(session_id: String, image: bool, data: Vec<u8>) -> Result<(), String> {
    if data.len() > 8 * 1024 * 1024 {
        return Err("Clipboard item too large".into());
    }
    send(
        SessionId(bytes(&session_id)?),
        Message::Clipboard { image, data },
    )
}
pub fn indicators() -> Result<String, String> {
    host(|h| serde_json::to_string(&h.indicators()).map_err(error))
}
pub fn grant_control(session_id: String, enabled: bool) -> Result<(), String> {
    host(|h| {
        h.control(SessionId(bytes(&session_id)?), enabled)
            .map_err(error)
    })?;
    changed();
    Ok(())
}
pub fn swap_gamepad_slots(slot_a: u8, slot_b: u8) -> Result<(), String> {
    let slot = |i: u8| {
        wd_input::SLOTS
            .get(i.wrapping_sub(1) as usize)
            .copied()
            .ok_or("Invalid slot")
    };
    host(|h| {
        h.swap_gamepad_slots(slot(slot_a)?, slot(slot_b)?)
            .map_err(error)
    })?;
    changed();
    Ok(())
}
pub fn audit(index: u64, count: u32) -> Result<String, String> {
    host(|h| {
        let journal = h.journal();
        journal.verify(journal.head()).map_err(error)?;
        let mut entries = Vec::new();
        for i in index..index.saturating_add(count.min(200) as u64) {
            let Some(e) = journal.read(i).map_err(error)? else {
                break;
            };
            entries.push(e)
        }
        serde_json::to_string(&entries).map_err(error)
    })
}
pub fn wake_lan(mac: String) -> Result<(), String> {
    wd_net::wake_lan(
        bytes(&mac.replace([':', '-'], ""))?,
        std::net::SocketAddrV4::new(std::net::Ipv4Addr::BROADCAST, 9),
    )
    .map_err(error)
}
pub fn register_route(url: String) -> Result<String, String> {
    let (id, read) = wd_net::Mailbox::new(&url)
        .map_err(error)?
        .register()
        .map_err(error)?;
    Ok(json!({"route":hex::encode(id.0),"reader":hex::encode(read.0)}).to_string())
}
pub fn audio_config(session_id: String, profile: String) -> Result<(), String> {
    let p: AudioProfile = serde_json::from_str(&profile).map_err(error)?;
    let id = SessionId(bytes(&session_id)?);
    host(|h| {
        let s = h.current(id).map_err(error)?;
        if !s.scope.permissions.audio {
            return Err("Audio denied".into());
        }
        emit(json!({"session":session_id,"audio":p}));
        Ok(())
    })
}
pub fn create_display(video: String) -> Result<u64, String> {
    display(serde_json::from_str(&video).map_err(error)?)
}
pub fn destroy_display(id: u64) -> Result<(), String> {
    remove_display(id)
}
pub fn create_seat(display_id: u64, uid: u32) -> Result<String, String> {
    seat(display_id, uid)
}
pub fn launch_app(seat_id: String, path: String) -> Result<(), String> {
    launch(WorkspaceId(bytes(&seat_id)?), path)
}
pub fn move_window(from: u64, to: u64) -> Result<(), String> {
    transfer(from, to, false)
}
pub fn restore_window() -> Result<(), String> {
    transfer(0, 0, true)
}
/// Both endpoints supply the route pair, and the receiving LAN agent must
/// separately authorize a MAC and a pinned peer with wake permission.
pub fn exchange_signal(
    url: String,
    routing: Vec<String>,
    peer: String,
    initiator: bool,
    payload: String,
    allowed_mac: Option<String>,
) -> Result<String, String> {
    use wd_session::relay::{Rendezvous, Routes};
    let mailbox = wd_net::Mailbox::new(&url).map_err(error)?;
    let [route, reader, remote] = routing.as_slice() else {
        return Err("Expected inbox, reader and remote".into());
    };
    let routes = Routes {
        inbox: RouteToken(bytes(route)?),
        read: RouteToken(bytes(reader)?),
        remote: RouteToken(bytes(remote)?),
    };
    let r = Rendezvous::new(&mailbox, routes);
    let mut keys = r
        .pair(
            identity()?,
            DeviceId(bytes(&peer)?),
            initiator,
            &wd_crypto::Trust(wd_crypto::SystemVault),
        )
        .map_err(error)?;
    let outgoing: Signal = serde_json::from_str(&payload).map_err(error)?;
    r.send(&mut keys, outgoing).map_err(error)?;
    let received = r.read(&mut keys).map_err(error)?;
    if matches!(received, Signal::Wake(_)) {
        let permitted = bytes(&allowed_mac.ok_or("Wake disabled")?.replace([':', '-'], ""))?;
        host(|h| {
            use wd_session::{Credential, SessionManager};
            let id = h
                .accept(
                    &keys,
                    std::net::Ipv4Addr::LOCALHOST.into(),
                    Credential::Paired,
                )
                .map_err(error)?;
            let result = h.wake(id, received.clone(), permitted).map_err(error);
            h.terminate(id);
            result
        })?;
    }
    serde_json::to_string(&received).map_err(error)
}
pub fn send_file(
    session_id: String,
    name: String,
    data: Vec<u8>,
    drag: bool,
) -> Result<(), String> {
    if data.len() > 64 * 1024 * 1024 || name.len() > 180 {
        return Err("File or name exceeds the transfer limit".into());
    }
    send(
        SessionId(bytes(&session_id)?),
        Message::File { name, data, drag },
    )
}
pub fn configure_tablet(display_id: u64, transport: String, pen: bool) -> Result<(), String> {
    let link = match transport.as_str() {
        "usb" => TabletLink::UsbAdbReverse,
        "bluetooth-pan" => TabletLink::Bluetooth,
        "lan" => TabletLink::Lan,
        "internet" => TabletLink::Internet,
        _ => return Err("Unknown transport".into()),
    };
    configure_display(display_id, link, pen)
}
pub fn display_targets() -> Result<String, String> {
    list_sources()
}
pub fn run_diagnostics(stun: Option<String>) -> Vec<String> {
    wd_doctor::diagnostics(stun)
}
pub fn forget_peer(device_id: String) -> Result<(), String> {
    let id = DeviceId(bytes(&device_id)?);
    let mut trust = TRUST.lock().map_err(error)?;
    revoke_device(id)?;
    trust.forget(id).map_err(error)
}
/// Read only the session buffer received from the remote peer.
pub fn session_clipboard(session_id: String, image: bool) -> Result<Vec<u8>, String> {
    let id = SessionId(bytes(&session_id)?);
    host(|h| h.clipboard(id, image, None).map_err(error))
}
