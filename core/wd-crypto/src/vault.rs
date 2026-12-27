use super::*;
use ed25519_dalek::{SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;
pub type Secret = Zeroizing<Vec<u8>>;
pub trait Vault: Send {
    fn load(&self, name: &str) -> Result<Option<Secret>, Error>;
    fn save(&mut self, name: &str, data: &[u8]) -> Result<(), Error>;
}
#[cfg(any(windows, target_os = "linux"))]
#[derive(Default)]
pub struct SystemVault;
#[cfg(windows)]
impl Vault for SystemVault {
    fn load(&self, name: &str) -> Result<Option<Secret>, Error> {
        let entry = keyring::Entry::new("WorldDesktop.v1", name).map_err(|_| Error::Unavailable)?;
        match entry.get_secret() {
            Ok(bytes) => Ok(Some(Secret::new(bytes))),
            Err(keyring::Error::NoEntry) => Ok(None),
            _ => Err(Error::Unavailable),
        }
    }
    fn save(&mut self, name: &str, data: &[u8]) -> Result<(), Error> {
        keyring::Entry::new("WorldDesktop.v1", name)
            .and_then(|e| e.set_secret(data))
            .map_err(|_| Error::Unavailable)
    }
}
#[cfg(target_os = "linux")]
impl Vault for SystemVault {
    fn load(&self, name: &str) -> Result<Option<Secret>, Error> {
        use secret_service::{blocking::SecretService, EncryptionType};
        let service = SecretService::connect(EncryptionType::Dh).map_err(|_| Error::Unavailable)?;
        let items = service
            .search_items([("application", "WorldDesktop.v1"), ("name", name)].into())
            .map_err(|_| Error::Unavailable)?;
        if !items.locked.is_empty() || items.unlocked.len() > 1 {
            return Err(Error::Unavailable);
        }
        items
            .unlocked
            .first()
            .map(|item| {
                item.get_secret()
                    .map(Secret::new)
                    .map_err(|_| Error::Unavailable)
            })
            .transpose()
    }
    fn save(&mut self, name: &str, data: &[u8]) -> Result<(), Error> {
        use secret_service::{blocking::SecretService, EncryptionType};
        let service = SecretService::connect(EncryptionType::Dh).map_err(|_| Error::Unavailable)?;
        let c = service
            .get_default_collection()
            .map_err(|_| Error::Unavailable)?;
        c.create_item(
            "World Desktop",
            [("application", "WorldDesktop.v1"), ("name", name)].into(),
            data,
            true,
            "application/octet-stream",
        )
        .map_err(|_| Error::Unavailable)?;
        Ok(())
    }
}
pub struct Identity {
    pub id: DeviceId,
    pub(crate) key: SigningKey,
}
impl Identity {
    pub fn public(&self) -> [u8; 32] {
        self.key.verifying_key().to_bytes()
    }
    pub fn generate() -> Self {
        Self {
            id: DeviceId(random()),
            key: SigningKey::generate(&mut rand::rngs::OsRng),
        }
    }
}
pub fn fingerprint(key: &[u8; 32]) -> Fingerprint {
    Fingerprint(Sha256::digest(key).into())
}
pub struct Trust<V>(pub V);
fn label(id: DeviceId) -> String {
    format!("peer-{}", hex::encode(id.0))
}
impl<V: Vault> Trust<V> {
    pub fn identity(&mut self) -> Result<Identity, Error> {
        if let Some(raw) = self.0.load("identity")? {
            if raw.len() != 64 {
                return Err(Error::Unavailable);
            }
            return Ok(Identity {
                id: DeviceId(raw[..32].try_into().map_err(|_| Error::Unavailable)?),
                key: SigningKey::from_bytes(raw[32..].try_into().map_err(|_| Error::Unavailable)?),
            });
        }
        let device = Identity::generate();
        let mut bytes = Secret::new(device.id.0.to_vec());
        bytes.extend_from_slice(device.key.as_bytes());
        self.0.save("identity", &bytes)?;
        Ok(device)
    }
    pub fn pinned(&self, id: DeviceId) -> Result<Option<Fingerprint>, Error> {
        self.0
            .load(&label(id))?
            .map(|data| {
                let (digest, key) = data.split_first_chunk::<32>().ok_or(Error::Unavailable)?;
                if !key.is_empty()
                    && fingerprint(key.try_into().map_err(|_| Error::Unavailable)?).0 != *digest
                {
                    return Err(Error::Unavailable);
                }
                Ok(Fingerprint(*digest))
            })
            .transpose()
    }
    /// Only call from the local approval surface after comparing fingerprints.
    pub fn approve(
        &mut self,
        id: DeviceId,
        old: Option<Fingerprint>,
        key: [u8; 32],
    ) -> Result<(), Error> {
        if VerifyingKey::from_bytes(&key)
            .map_err(|_| Error::Untrusted)?
            .is_weak()
            || self.pinned(id)? != old
        {
            return Err(Error::Untrusted);
        }
        if old.is_some() {
            self.forget(id)?;
        }
        self.0
            .save(&label(id), &[fingerprint(&key).0, key].concat())
    }
}
impl<V: Vault> KeyStore for Trust<V> {
    fn generate_device(&mut self) -> Result<DeviceId, Error> {
        Ok(self.identity()?.id)
    }
    fn check_pin(&self, id: DeviceId, key: Fingerprint) -> Result<PinStatus, Error> {
        Ok(match self.pinned(id)? {
            None => PinStatus::FirstContact,
            Some(k) if k == key => PinStatus::Match,
            Some(previous) => PinStatus::Changed { previous },
        })
    }
    fn confirm_pin(
        &mut self,
        id: DeviceId,
        old: Option<Fingerprint>,
        new: Fingerprint,
    ) -> Result<(), Error> {
        if self.pinned(id)? != old {
            return Err(Error::Untrusted);
        }
        if old.is_some() {
            self.forget(id)?;
        }
        self.0.save(&label(id), &new.0)
    }
}
