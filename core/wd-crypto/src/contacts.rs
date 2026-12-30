//! The local OS account owns this roster. A remote party cannot select its
//! group. Persist an exact device + fingerprint, keeping opt-in monitor grants in separate vault records.
use super::{DeviceId, Error, Fingerprint, Trust, Vault};
use serde::{Deserialize, Serialize};
use wd_protocol::{decode, encode, Permissions, Tier};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedAccess {
    pub device: DeviceId,
    pub fingerprint: Fingerprint,
    pub monitor: String,
    pub address: std::net::SocketAddr,
    pub permissions: Permissions,
    pub auto_control: bool,
    pub wake_target: Option<[u8; 6]>,
}

// Keep the same vault key so revocation also removes pre-1.3 grants.
// Bincode tuples are positional. An old record never implies consent to input.
fn decode_access(blob: &[u8]) -> Result<Option<SavedAccess>, Error> {
    if let Some(record) = blob.strip_prefix(b"WD3") {
        return decode(record).map_err(|_| Error::Unavailable);
    }
    if let Some(record) = blob.strip_prefix(b"WD2") {
        type V2 = (
            DeviceId,
            Fingerprint,
            String,
            std::net::SocketAddr,
            Permissions,
            bool,
        );
        let old: Option<V2> = decode(record).map_err(|_| Error::Unavailable)?;
        return Ok(old.map(
            |(device, fingerprint, monitor, address, permissions, auto_control)| SavedAccess {
                device,
                fingerprint,
                monitor,
                address,
                permissions,
                auto_control,
                wake_target: None,
            },
        ));
    }
    type Legacy = (
        DeviceId,
        Fingerprint,
        String,
        std::net::SocketAddr,
        Permissions,
    );
    let old: Option<Legacy> = decode(blob).map_err(|_| Error::Unavailable)?;
    Ok(
        old.map(|(device, fingerprint, monitor, address, mut permissions)| {
            permissions.keyboard = false;
            permissions.mouse = false;
            SavedAccess {
                device,
                fingerprint,
                monitor,
                address,
                permissions,
                auto_control: false,
                wake_target: None,
            }
        }),
    )
}

fn access_name(id: DeviceId) -> String {
    format!("own-access-v1-{}", hex::encode(id.0))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Contact {
    pub device: DeviceId,
    pub fingerprint: Fingerprint,
    pub account: String,
    pub tier: Tier,
}

fn name(page: u8) -> String {
    format!("contacts-v1-{page:02x}")
}
fn page(id: DeviceId) -> u8 {
    id.0[0] >> 4
}

impl<V: Vault> Trust<V> {
    pub fn saved_access(&self, c: &Contact) -> Result<Option<SavedAccess>, Error> {
        if c.tier != Tier::OwnDevice {
            return Ok(None);
        }
        let Some(blob) = self.0.load(&access_name(c.device))? else {
            return Ok(None);
        };
        let saved = decode_access(&blob)?;
        Ok(saved.filter(|a| a.device == c.device && a.fingerprint == c.fingerprint))
    }

    pub fn save_access(&mut self, id: DeviceId, access: Option<SavedAccess>) -> Result<(), Error> {
        if let Some(a) = &access {
            let c = self.contact(id)?.ok_or(Error::Untrusted)?;
            if c.tier != Tier::OwnDevice
                || id != a.device
                || a.fingerprint != c.fingerprint
                || a.monitor.trim().is_empty()
                || a.address.port() < 1024
                || a.wake_target
                    .is_some_and(|mac| !a.permissions.wake || mac == [0; 6] || mac[0] & 1 != 0)
            {
                return Err(Error::Untrusted);
            }
        }
        let mut data = b"WD3".to_vec();
        data.extend(encode(&access).map_err(|_| Error::Unavailable)?);
        if data.len() > 2400 {
            return Err(Error::Unavailable);
        }
        self.0.save(&access_name(id), &data)
    }

    fn members(&self, n: u8) -> Result<Vec<Contact>, Error> {
        let Some(blob) = self.0.load(&name(n))? else {
            return Ok(Vec::new());
        };
        let items: Vec<Contact> = decode(&blob).map_err(|_| Error::Unavailable)?;
        if items
            .iter()
            .any(|c| page(c.device) != n || c.tier == Tier::GuestById)
        {
            return Err(Error::Unavailable);
        }
        Ok(items)
    }
    fn save_members(&mut self, n: u8, items: &[Contact]) -> Result<(), Error> {
        let data = encode(&items).map_err(|_| Error::Unavailable)?;
        // Keep individual values within the Credential Manager blob limit.
        if data.len() > 2400 {
            return Err(Error::Unavailable);
        }
        self.0.save(&name(n), &data)
    }
    pub fn contacts(&self) -> Result<Vec<Contact>, Error> {
        let mut contacts = Vec::new();
        for n in 0..16 {
            for c in self.members(n)? {
                if self.pinned(c.device)? == Some(c.fingerprint) {
                    contacts.push(c)
                }
            }
        }
        Ok(contacts)
    }
    pub fn contact(&self, id: DeviceId) -> Result<Option<Contact>, Error> {
        let Some(pin) = self.pinned(id)? else {
            return Ok(None);
        };
        Ok(self
            .members(page(id))?
            .into_iter()
            .find(|c| c.device == id && c.fingerprint == pin))
    }
    pub fn remember(
        &mut self,
        id: DeviceId,
        account: String,
        tier: Tier,
    ) -> Result<Contact, Error> {
        if tier == Tier::GuestById
            || account.trim().is_empty()
            || account.len() > 96
            || account.chars().any(char::is_control)
        {
            return Err(Error::Untrusted);
        }
        let fingerprint = self.pinned(id)?.ok_or(Error::Untrusted)?;
        let c = Contact {
            device: id,
            account: account.trim().to_owned(),
            tier,
            fingerprint,
        };
        let mut members = self.members(page(id))?;
        if members
            .iter()
            .any(|p| p.device == id && p.tier == Tier::OwnDevice)
        {
            self.save_access(id, None)?;
        }
        members.retain(|p| p.device != id);
        members.push(c.clone());
        self.save_members(page(id), &members)?;
        Ok(c)
    }
    pub fn forget(&mut self, id: DeviceId) -> Result<(), Error> {
        let mut members = self.members(page(id))?;
        let initial = members.len();
        if members
            .iter()
            .any(|p| p.device == id && p.tier == Tier::OwnDevice)
        {
            self.save_access(id, None)?;
        }
        members.retain(|p| p.device != id);
        if members.len() != initial {
            self.save_members(page(id), &members)?
        }
        Ok(())
    }
}
