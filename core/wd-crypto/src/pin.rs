use super::*;
use argon2::{password_hash::SaltString, Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use std::{collections::HashMap, net::IpAddr, time::Instant};

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum Budget {
    Host,
    Ip(IpAddr),
    Device(DeviceId),
}
#[derive(Default)]
pub struct Limiter {
    entries: HashMap<Budget, (u8, Instant)>,
}
impl Limiter {
    fn check(&self, keys: &[Budget], now: Instant) -> Result<(), Error> {
        let delay = keys
            .iter()
            .filter_map(|k| self.entries.get(k))
            .filter_map(|(_, end)| end.checked_duration_since(now))
            .filter(|wait| !wait.is_zero())
            .max();
        if let Some(wait) = delay {
            return Err(Error::RetryAfter(wait));
        }
        Ok(())
    }
    fn fail(&mut self, keys: &[Budget], now: Instant) -> Duration {
        self.entries
            .retain(|_, (_, end)| now.saturating_duration_since(*end) < Duration::from_secs(900));
        let mut wait = Duration::ZERO;
        for &k in keys {
            let e = self.entries.entry(k).or_insert((0, now));
            let delay = Duration::from_secs((1u64 << e.0.min(9)).min(300));
            e.0 = e.0.saturating_add(1);
            e.1 = now + delay;
            wait = wait.max(delay);
        }
        wait
    }
}
impl PinLimiter for Limiter {
    fn admit(&mut self, ip: IpAddr) -> Result<(), Error> {
        self.check(&[Budget::Host, Budget::Ip(ip)], Instant::now())
    }
    fn failed(&mut self, ip: IpAddr) -> Duration {
        self.fail(&[Budget::Host, Budget::Ip(ip)], Instant::now())
    }
}
pub struct HostPin {
    hash: zeroize::Zeroizing<String>,
    limits: Limiter,
}
impl HostPin {
    pub fn new(pin: &[u8]) -> Result<Self, Error> {
        if !(6..=32).contains(&pin.len()) || !pin.iter().all(u8::is_ascii_digit) {
            return Err(Error::Authentication);
        }
        let salt = SaltString::generate(&mut rand::rngs::OsRng);
        let hash = Argon2::default()
            .hash_password(pin, &salt)
            .map_err(|_| Error::Unavailable)?
            .to_string();
        Ok(Self {
            hash: zeroize::Zeroizing::new(hash),
            limits: Limiter::default(),
        })
    }
    pub fn verify(&mut self, ip: IpAddr, device: DeviceId, pin: &[u8]) -> Result<(), Error> {
        let keys = [Budget::Host, Budget::Ip(ip), Budget::Device(device)];
        self.limits
            .check(&keys, Instant::now())
            .map_err(|_| Error::Authentication)?;
        let hash = PasswordHash::new(&self.hash).map_err(|_| Error::Unavailable)?;
        if pin.len() > 32 || Argon2::default().verify_password(pin, &hash).is_err() {
            self.limits.fail(&keys, Instant::now());
            return Err(Error::Authentication);
        }
        for k in keys {
            self.limits.entries.remove(&k);
        }
        Ok(())
    }
}
#[test]
fn host_pin_enforces_cooldown_and_accepts_at_deadline() {
    let mut pin = HostPin::new(b"123456").unwrap();
    let ip = [192, 0, 2, 1].into();
    let device = DeviceId([4; 32]);
    assert_eq!(
        pin.verify(ip, device, b"000000"),
        Err(Error::Authentication)
    );
    let end = pin.limits.entries[&Budget::Host].1;
    assert_eq!(
        pin.limits
            .check(&[Budget::Host], end - Duration::from_millis(1)),
        Err(Error::RetryAfter(Duration::from_millis(1)))
    );
    assert!(pin.limits.check(&[Budget::Host], end).is_ok());
    assert_eq!(
        pin.verify(ip, device, b"123456"),
        Err(Error::Authentication)
    );
    for (_, deadline) in pin.limits.entries.values_mut() {
        *deadline = Instant::now();
    }
    pin.verify(ip, device, b"123456").unwrap();
    assert!(pin.limits.entries.is_empty());
}
#[test]
fn exponential_backoff_covers_rotating_addresses() {
    let mut l = Limiter::default();
    let ip = "192.0.2.1".parse().unwrap();
    for seconds in [1, 2, 4, 8, 16, 32, 64, 128, 256, 300, 300] {
        assert_eq!(l.failed(ip).as_secs(), seconds);
        assert!(l.admit("192.0.2.2".parse().unwrap()).is_err());
    }
}
