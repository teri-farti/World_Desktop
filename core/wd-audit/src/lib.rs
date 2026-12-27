//! Host-local records only. Deliberately separate from wire types.
use wd_protocol::{DeviceId, Fingerprint, Permissions, SessionId, WorkspaceId};
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone)]
pub enum Event {
    Connected,
    Disconnected,
    Control(bool),
    Microphone(bool),
    Listening(bool),
    Suspended,
    Resumed,
    Used(Permissions),
    File { name: String, bytes: u64 },
    Launched(String),
    WindowTitle(String),
    Site(String),
}
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone)]
pub struct Record {
    pub at_unix_ms: u64,
    pub session: SessionId,
    pub peer: DeviceId,
    pub fingerprint: Fingerprint,
    pub workspace: Option<WorkspaceId>,
    pub event: Event,
}
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone)]
pub struct Entry {
    pub index: u64,
    pub previous: [u8; 32],
    pub digest: [u8; 32],
    pub record: Record,
}
pub trait LocalJournal {
    fn append(&mut self, record: Record) -> std::io::Result<[u8; 32]>;
    fn verify(&self, trusted_head: [u8; 32]) -> std::io::Result<()>;
    fn read(&self, index: u64) -> std::io::Result<Option<Entry>>;
}

use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::Mutex,
};
use wd_crypto::Vault;
const MAX_ENTRY: usize = 64 * 1024;
const HEAD: &str = "audit-head-v1";
fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "audit chain or trusted head mismatch",
    )
}
fn digest(index: u64, previous: [u8; 32], record: &Record) -> io::Result<[u8; 32]> {
    Ok(Sha256::new()
        .chain_update(b"wd-audit/v1")
        .chain_update(index.to_be_bytes())
        .chain_update(previous)
        .chain_update(serde_json::to_vec(record)?)
        .finalize()
        .into())
}
fn checkpoint(n: u64, head: [u8; 32]) -> Vec<u8> {
    [n.to_be_bytes().as_slice(), &head].concat()
}
fn read_entry(file: &mut File) -> io::Result<Entry> {
    let mut len = [0; 4];
    file.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_ENTRY {
        return Err(invalid());
    }
    let mut buf = vec![0; len];
    file.read_exact(&mut buf)?;
    let e: Entry = serde_json::from_slice(&buf)?;
    if serde_json::to_vec(&e)? != buf {
        return Err(invalid());
    }
    Ok(e)
}
pub struct Journal<V> {
    vault: V,
    file: Mutex<File>,
    offsets: Vec<(u64, [u8; 32])>,
    head: [u8; 32],
    len: u64,
    poisoned: bool,
}
impl<V: Vault> Journal<V> {
    pub fn open(path: impl AsRef<Path>, vault: V) -> io::Result<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            let mut dirs = std::fs::DirBuilder::new();
            dirs.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                dirs.mode(0o700);
            }
            dirs.create(parent)?;
        }
        let mut options = OpenOptions::new();
        options.create(true).read(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(path)?;
        file.try_lock().map_err(io::Error::other)?;
        let len = file.metadata()?.len();
        let mut offsets = Vec::new();
        let mut head = [0; 32];
        while file.stream_position()? < len {
            let offset = file.stream_position()?;
            let e = read_entry(&mut file)?;
            if e.index != offsets.len() as u64
                || e.previous != head
                || digest(e.index, head, &e.record)? != e.digest
            {
                return Err(invalid());
            }
            head = e.digest;
            offsets.push((offset, head));
        }
        let journal = Self {
            vault,
            file: Mutex::new(file),
            offsets,
            head,
            len,
            poisoned: false,
        };
        journal.anchor()?;
        Ok(journal)
    }
    fn anchor(&self) -> io::Result<()> {
        match self.vault.load(HEAD).map_err(|_| invalid())? {
            None if self.len == 0 => Ok(()),
            Some(b) if *b == checkpoint(self.offsets.len() as u64, self.head) => Ok(()),
            _ => Err(invalid()),
        }
    }
    pub fn head(&self) -> [u8; 32] {
        self.head
    }
    pub fn count(&self) -> u64 {
        self.offsets.len() as u64
    }
}
impl<V: Vault> LocalJournal for Journal<V> {
    fn append(&mut self, mut record: Record) -> io::Result<[u8; 32]> {
        if self.poisoned {
            return Err(invalid());
        }
        // Never replace an unexpected OS checkpoint with a new one.
        self.anchor()?;
        if let Event::WindowTitle(title) = &record.event {
            if let Some(site) = title.split_whitespace().find(|word| {
                url::Url::parse(word)
                    .is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
            }) {
                record.event = Event::Site(site.to_owned());
            }
        }
        if let Event::WindowTitle(title) = &mut record.event {
            if let Some(i) = title.find(['?', '#']) {
                title.truncate(i)
            }
        }
        if let Event::Site(site) = &mut record.event {
            let mut url = url::Url::parse(site).map_err(|_| invalid())?;
            if !matches!(url.scheme(), "http" | "https") {
                return Err(invalid());
            }
            url.set_query(None);
            url.set_fragment(None);
            url.set_username("").map_err(|_| invalid())?;
            url.set_password(None).map_err(|_| invalid())?;
            *site = url.into();
        }
        let index = self.count();
        let next = digest(index, self.head, &record)?;
        let bytes = serde_json::to_vec(&Entry {
            index,
            previous: self.head,
            digest: next,
            record,
        })?;
        if bytes.len() > MAX_ENTRY {
            return Err(invalid());
        }
        let file = self.file.get_mut().map_err(|_| invalid())?;
        if file.metadata()?.len() != self.len {
            return Err(invalid());
        }
        self.poisoned = true;
        file.write_all(&(bytes.len() as u32).to_be_bytes())?;
        file.write_all(&bytes)?;
        file.sync_data()?;
        self.vault
            .save(HEAD, &checkpoint(index + 1, next))
            .map_err(|_| invalid())?;
        self.offsets.push((self.len, next));
        self.len += 4 + bytes.len() as u64;
        self.head = next;
        self.poisoned = false;
        Ok(next)
    }
    fn verify(&self, trusted_head: [u8; 32]) -> io::Result<()> {
        self.anchor()?;
        let mut file = self.file.lock().map_err(|_| invalid())?;
        if self.poisoned || file.metadata()?.len() != self.len {
            return Err(invalid());
        }
        file.rewind()?;
        let mut prev = [0; 32];
        for i in 0..self.count() {
            let e = read_entry(&mut file)?;
            if e.index != i || e.previous != prev || e.digest != digest(i, prev, &e.record)? {
                return Err(invalid());
            }
            prev = e.digest;
        }
        if file.stream_position()? != self.len || prev != trusted_head || prev != self.head {
            return Err(invalid());
        }
        Ok(())
    }
    fn read(&self, index: u64) -> io::Result<Option<Entry>> {
        let Some(&(offset, expected)) = self
            .offsets
            .get(usize::try_from(index).map_err(|_| invalid())?)
        else {
            return Ok(None);
        };
        let mut file = self.file.lock().map_err(|_| invalid())?;
        if self.poisoned || file.metadata()?.len() != self.len {
            return Err(invalid());
        }
        file.seek(SeekFrom::Start(offset))?;
        let entry = read_entry(&mut file)?;
        if entry.index != index
            || entry.digest != expected
            || digest(index, entry.previous, &entry.record)? != entry.digest
        {
            return Err(invalid());
        }
        Ok(Some(entry))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default, Clone)]
    struct Anchor(Option<wd_crypto::Secret>);
    impl Vault for Anchor {
        fn load(&self, _: &str) -> Result<Option<wd_crypto::Secret>, wd_crypto::Error> {
            Ok(self.0.clone())
        }
        fn save(&mut self, _: &str, b: &[u8]) -> Result<(), wd_crypto::Error> {
            self.0 = Some(wd_crypto::Secret::new(b.to_vec()));
            Ok(())
        }
    }
    fn record(n: u64) -> Record {
        Record {
            at_unix_ms: n,
            session: SessionId([1; 16]),
            peer: DeviceId([2; 32]),
            workspace: None,
            fingerprint: Fingerprint([3; 32]),
            event: Event::Connected,
        }
    }

    #[test]
    fn verify_detects_changed_record_and_deleted_middle_entry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        let mut j = Journal::open(&path, Anchor::default()).unwrap();
        for n in 1..=3 {
            j.append(record(n)).unwrap();
        }
        let start = j.offsets[1].0 as usize;
        let end = j.offsets[2].0 as usize;
        let mut bytes = vec![];
        let file = j.file.get_mut().unwrap();
        file.rewind().unwrap();
        file.read_to_end(&mut bytes).unwrap();
        // Keep valid JSON and the same length. Supply a separate file as verification input.
        let mut changed = bytes.clone();
        let field = br#""at_unix_ms":2"#;
        let pos = changed[start..end]
            .windows(field.len())
            .position(|s| s == field)
            .unwrap();
        changed[start + pos + field.len() - 1] = b'9';
        let rewrite = |j: &mut Journal<Anchor>, content: &[u8]| {
            let mut f = tempfile::tempfile().unwrap();
            f.write_all(content).unwrap();
            *j.file.get_mut().unwrap() = f;
        };
        rewrite(&mut j, &changed);
        assert!(j.verify(j.head()).is_err());
        assert!(j.read(1).is_err());
        rewrite(&mut j, &bytes);
        j.verify(j.head()).unwrap();
        let anchor = j.vault.clone();
        bytes.drain(start..end);
        rewrite(&mut j, &bytes);
        assert!(j.verify(j.head()).is_err());
        drop(j);
        std::fs::write(&path, &bytes).unwrap();
        assert!(Journal::open(&path, anchor).is_err());
    }

    #[test]
    fn first_launch_creates_private_nested_log_directory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Иван Петров/World Desktop/sessions.wda");
        let anchor = Anchor::default();
        for _ in 0..2 {
            assert_eq!(Journal::open(&path, anchor.clone()).unwrap().count(), 0);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for entry in [path.as_path(), path.parent().unwrap()] {
                assert_eq!(entry.metadata().unwrap().permissions().mode() & 0o077, 0);
            }
        }
    }

    #[test]
    fn changed_checkpoint_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let mut j = Journal::open(dir.path().join("log"), Anchor::default()).unwrap();
        j.append(record(1)).unwrap();
        j.vault.0 = None;
        assert!(j.append(record(2)).is_err());
        assert!(j.vault.0.is_none());
        assert_eq!(j.count(), 1);
    }

    #[test]
    fn chain_rejects_edits_and_truncation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        let mut j = Journal::open(&path, Anchor::default()).unwrap();
        let rec = Record {
            at_unix_ms: 1,
            session: SessionId([1; 16]),
            peer: DeviceId([1; 32]),
            workspace: None,
            fingerprint: Fingerprint([2; 32]),
            event: Event::Site("https://a:secret@example.com/test?secret#secret".into()),
        };
        j.append(rec.clone()).unwrap();
        let end = j.len as usize;
        let mut title = rec;
        title.event =
            Event::WindowTitle("Browser https://a:secret@example.com/test?secret#secret".into());
        j.append(title).unwrap();
        assert!(
            matches!(j.read(1).unwrap().unwrap().record.event,Event::Site(url) if url=="https://example.com/test")
        );
        j.verify(j.head()).unwrap();
        assert!(j.verify([0; 32]).is_err());
        let anchor = j.vault.clone();
        drop(j);
        let mut bytes = std::fs::read(&path).unwrap();
        assert!(!bytes.windows(6).any(|s| s == b"secret"));
        assert_eq!(Journal::open(&path, anchor.clone()).unwrap().count(), 2);
        std::fs::write(&path, &bytes[..end]).unwrap();
        assert!(Journal::open(&path, anchor.clone()).is_err());
        bytes[30] ^= 1;
        std::fs::write(&path, bytes).unwrap();
        assert!(Journal::open(&path, anchor).is_err());
    }
}
