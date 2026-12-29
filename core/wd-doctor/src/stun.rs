use rand::{rngs::OsRng, RngCore};
use std::{
    io,
    net::{Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket},
    time::Duration,
};
#[derive(Debug, PartialEq)]
pub enum Nat {
    Open,
    FullCone,
    Symmetric,
    Unknown,
}
const COOKIE: u32 = 0x2112a442;
const DEFAULTS: [&str; 2] = ["stun.l.google.com:19302", "stun.cloudflare.com:3478"];

pub fn automatic() -> io::Result<Nat> {
    probe(DEFAULTS[0], Some(DEFAULTS[1])).or_else(|_| discover(DEFAULTS[1]))
}
fn bad() -> io::Error {
    io::ErrorKind::InvalidData.into()
}
fn parse(b: &[u8], tx: &[u8; 12]) -> io::Result<(SocketAddr, Option<SocketAddr>)> {
    if b.len() < 20
        || b[..2] != [1, 1]
        || b[4..8] != COOKIE.to_be_bytes()
        || b[8..20] != *tx
        || usize::from(u16::from_be_bytes([b[2], b[3]])) + 20 != b.len()
    {
        return Err(bad());
    }
    let mut mapped = None;
    let mut other = None;
    let mut attrs = &b[20..];
    while !attrs.is_empty() {
        if attrs.len() < 4 {
            return Err(bad());
        }
        let kind = u16::from_be_bytes([attrs[0], attrs[1]]);
        let n = u16::from_be_bytes([attrs[2], attrs[3]]) as usize;
        let v = attrs.get(4..4 + n).ok_or_else(bad)?;
        if matches!(kind, 0x20 | 1 | 0x802c | 5) && v.len() == 8 && v[1] == 1 {
            let mask = if kind == 0x20 { COOKIE } else { 0 };
            let port = u16::from_be_bytes([v[2], v[3]]) ^ (mask >> 16) as u16;
            let ip =
                Ipv4Addr::from(u32::from_be_bytes(v[4..].try_into().map_err(|_| bad())?) ^ mask);
            if port == 0 || ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() {
                return Err(bad());
            }
            let addr = (ip, port).into();
            if matches!(kind, 5 | 0x802c) {
                other = Some(addr)
            } else {
                mapped = Some(addr)
            }
        }
        attrs = attrs.get(4 + n.next_multiple_of(4)..).ok_or_else(bad)?;
    }
    Ok((mapped.ok_or_else(bad)?, other))
}
fn bind(
    s: &UdpSocket,
    server: SocketAddr,
    change: Option<SocketAddr>,
) -> io::Result<(SocketAddr, Option<SocketAddr>)> {
    let mut tx = [0; 12];
    OsRng.fill_bytes(&mut tx);
    let mut msg = vec![0, 1, 0, if change.is_some() { 8 } else { 0 }];
    msg.extend(COOKIE.to_be_bytes());
    msg.extend(tx);
    if change.is_some() {
        msg.extend([0, 3, 0, 4, 0, 0, 0, 6]);
    }
    s.send_to(&msg, server)?;
    let mut b = [0; 1500];
    let (n, from) = s.recv_from(&mut b)?;
    if from != change.unwrap_or(server) {
        return Err(bad());
    }
    parse(&b[..n], &tx)
}
pub fn discover(uri: &str) -> io::Result<Nat> {
    probe(uri, None)
}
fn resolve(uri: &str) -> io::Result<SocketAddr> {
    uri.trim_start_matches("stun:")
        .to_socket_addrs()?
        .find(SocketAddr::is_ipv4)
        .ok_or_else(bad)
}
fn probe(uri: &str, fallback: Option<&str>) -> io::Result<Nat> {
    let server = resolve(uri)?;
    let probe = UdpSocket::bind("0.0.0.0:0")?;
    probe.connect(server)?;
    let s = UdpSocket::bind((probe.local_addr()?.ip(), 0))?;
    s.set_read_timeout(Some(Duration::from_millis(1200)))?;
    let (mapped, other) = bind(&s, server, None)?;
    if mapped == s.local_addr()? {
        return Ok(Nat::Open);
    }
    let Some(other) = other else {
        // Compare mappings on the same socket. Equal mappings alone cannot
        // establish how the NAT filters incoming packets.
        if let Some(second) = fallback {
            if let Ok((addr, _)) = resolve(second).and_then(|dest| bind(&s, dest, None)) {
                if addr != mapped {
                    return Ok(Nat::Symmetric);
                }
            }
        }
        return Ok(Nat::Unknown);
    };
    let same_scope = match (server, other) {
        (SocketAddr::V4(a), SocketAddr::V4(b)) => {
            a.ip().is_loopback() == b.ip().is_loopback()
                && a.ip().is_private() == b.ip().is_private()
                && !b.ip().is_link_local()
        }
        _ => false,
    };
    if !same_scope || other.ip() == server.ip() || other.port() == server.port() {
        return Ok(Nat::Unknown);
    }
    let open = bind(&s, server, Some(other)).is_ok_and(|v| v.0 == mapped);
    let (second, _) = bind(&s, other, None)?;
    Ok(if second != mapped {
        Nat::Symmetric
    } else if open {
        Nat::FullCone
    } else {
        Nat::Unknown
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "contacts public STUN servers"]
    fn public_stun() {
        for server in DEFAULTS {
            for _ in 0..3 {
                let start = std::time::Instant::now();
                let result = discover(server);
                println!("{server} {result:?} {:?}", start.elapsed());
            }
        }
        println!("Automatic: {:?}", automatic().unwrap());
    }
    #[test]
    fn incomplete_stun_attributes_are_rejected() {
        let mut reply = vec![1, 1, 0, 0];
        reply.extend(COOKIE.to_be_bytes());
        reply.extend([4; 12]);
        reply.extend([0, 1, 0, 8, 0, 1, 0x10, 0x10, 127, 0, 0, 1]);
        for end in 20..reply.len() {
            reply[3] = (end - 20) as u8;
            assert!(parse(&reply[..end], &[4; 12]).is_err());
        }
        reply[3] = 12;
        assert!(parse(&reply, &[4; 12]).is_ok());
    }
    #[test]
    fn stun_loopback() {
        let s = UdpSocket::bind("127.0.0.1:0").unwrap();
        let server = s.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let mut req = [0; 20];
            let (_, addr) = s.recv_from(&mut req).unwrap();
            let mut res = req.to_vec();
            res[0] = 1;
            res[3] = 12;
            res.extend([0, 0x20, 0, 8, 0, 1]);
            res.extend((addr.port() ^ 0x2112).to_be_bytes());
            res.extend((u32::from(Ipv4Addr::LOCALHOST) ^ COOKIE).to_be_bytes());
            assert!(parse(&res, &[0; 12]).is_err());
            s.send_to(&res, addr).unwrap()
        });
        assert_eq!(discover(&server.to_string()).unwrap(), Nat::Open);
        handle.join().unwrap();
    }
}
