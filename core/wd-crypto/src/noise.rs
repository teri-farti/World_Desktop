use super::*;
use chacha20poly1305::{
    aead::{Aead, Payload},
    ChaCha20Poly1305, KeyInit,
};
use ed25519_dalek::{Signature, Signer, VerifyingKey};
use sha2::Sha256;
use wd_protocol::{decode, encode, MAX_CONTROL_BYTES};
use zeroize::Zeroizing;
use Error::Authentication as Auth;
impl From<snow::Error> for Error {
    fn from(_: snow::Error) -> Self {
        Auth
    }
}

/// NN exchanges fresh ephemeral keys. Both parties subsequently sign the final
/// handshake hash and their encrypted key contributions before accepting data.
pub struct Exchange {
    noise: snow::HandshakeState,
    initiator: bool,
    peer: DeviceId,
    local: DeviceId,
}
impl Exchange {
    pub fn new(local: DeviceId, peer: DeviceId, initiator: bool) -> Result<Self, Error> {
        if local == peer {
            return Err(Auth);
        }
        let (a, b) = if initiator {
            (local, peer)
        } else {
            (peer, local)
        };
        let prologue = [b"WorldDesktop/Noise/v1".as_slice(), &a.0, &b.0].concat();
        let builder =
            snow::Builder::new("Noise_NN_25519_ChaChaPoly_SHA256".parse()?).prologue(&prologue)?;
        Ok(Self {
            noise: if initiator {
                builder.build_initiator()?
            } else {
                builder.build_responder()?
            },
            initiator,
            peer,
            local,
        })
    }
    pub fn write(&mut self) -> Result<Vec<u8>, Error> {
        let mut buf = vec![0; 64];
        let n = self.noise.write_message(&[], &mut buf)?;
        buf.truncate(n);
        Ok(buf)
    }
    pub fn read(&mut self, msg: &[u8]) -> Result<(), Error> {
        if msg.len() != if self.initiator { 48 } else { 32 } {
            return Err(Auth);
        }
        self.noise.read_message(msg, &mut [])?;
        Ok(())
    }
    pub fn prove(self, device: &Identity) -> Result<(Proof, Vec<u8>), Error> {
        if device.id != self.local {
            return Err(Auth);
        }
        let hash = self.noise.get_handshake_hash().to_vec();
        let mut transport = self.noise.into_transport_mode()?;
        let seed = Zeroizing::new(random::<32>());
        let mut msg = Secret::new(device.public().to_vec());
        msg.extend_from_slice(seed.as_ref());
        let sig = device.key.sign(&signed(&hash, self.initiator, &msg));
        msg.extend_from_slice(&sig.to_bytes());
        let mut out = vec![0; 144];
        transport.write_message(&msg, &mut out)?;
        Ok((
            Proof {
                transport,
                hash,
                seed,
                initiator: self.initiator,
                peer: self.peer,
            },
            out,
        ))
    }
}
fn signed(hash: &[u8], initiator: bool, msg: &[u8]) -> Secret {
    Secret::new(
        [
            b"WorldDesktop/identity/v1".as_slice(),
            hash,
            &[initiator as u8],
            msg,
        ]
        .concat(),
    )
}
pub struct Proof {
    transport: snow::TransportState,
    hash: Vec<u8>,
    seed: Zeroizing<[u8; 32]>,
    initiator: bool,
    peer: DeviceId,
}
pub struct Verified {
    peer: DeviceId,
    public: [u8; 32],
    keys: Keys,
}
impl Verified {
    pub fn public(&self) -> [u8; 32] {
        self.public
    }
    pub fn finish(self, trust: &dyn KeyStore) -> Result<Keys, Error> {
        if trust.check_pin(self.peer, fingerprint(&self.public))? != PinStatus::Match {
            return Err(Error::Untrusted);
        }
        Ok(self.keys)
    }
}
impl Proof {
    pub fn verify(mut self, proof: &[u8]) -> Result<Verified, Error> {
        let mut msg = Secret::new(vec![0; 128]);
        if proof.len() != 144 || self.transport.read_message(proof, &mut msg)? != 128 {
            return Err(Auth);
        }
        let public = msg[..32].try_into().map_err(|_| Auth)?;
        let key = VerifyingKey::from_bytes(&public).map_err(|_| Auth)?;
        key.verify_strict(
            &signed(&self.hash, !self.initiator, &msg[..64]),
            &Signature::from_bytes(msg[64..].try_into().map_err(|_| Auth)?),
        )
        .map_err(|_| Auth)?;
        let other = &msg[32..64];
        let seeds = Secret::new(if self.initiator {
            [self.seed.as_slice(), other].concat()
        } else {
            [other, self.seed.as_slice()].concat()
        });
        let hk = hkdf::Hkdf::<Sha256>::new(Some(&self.hash), &seeds);
        let channel = |id: u8, from: bool| {
            let mut k = Zeroizing::new([0; 32]);
            hk.expand(&[id, from as u8], k.as_mut())
                .map_err(|_| Error::Unavailable)?;
            Ok::<_, Error>(Direction {
                cipher: ChaCha20Poly1305::new((&*k).into()),
                next: 0,
            })
        };
        let pair = |id| {
            Ok::<_, Error>(Cipher {
                tx: channel(id, self.initiator)?,
                rx: channel(id, !self.initiator)?,
            })
        };
        Ok(Verified {
            peer: self.peer,
            public,
            keys: Keys {
                peer: self.peer,
                fp: fingerprint(&public),
                signal: pair(0)?,
                control: pair(1)?,
                media: pair(2)?,
                audio: Some((
                    pair(3)?,
                    Datagrams {
                        cipher: pair(4)?,
                        seen: 0,
                    },
                )),
            },
        })
    }
}
pub struct Keys {
    peer: DeviceId,
    fp: Fingerprint,
    signal: Cipher,
    pub control: Cipher,
    pub media: Cipher,
    audio: Option<(Cipher, Datagrams)>,
}
/// Independent audio key space and bounded replay window for unordered datagrams.
pub struct Datagrams {
    cipher: Cipher,
    seen: u64,
}
impl Datagrams {
    pub fn send(&mut self, data: &[u8]) -> Result<Vec<u8>, Error> {
        self.cipher.send(data)
    }
    pub fn receive(&mut self, data: &[u8]) -> Result<Vec<u8>, Error> {
        let seq = u64::from_be_bytes(*data.first_chunk().ok_or(Auth)?);
        let next = self.cipher.rx.next;
        let age = next.saturating_sub(seq);
        if age > 64 || (age > 0 && self.seen & (1 << (age - 1)) != 0) {
            return Err(Error::Replay);
        }
        // Commit the replay bit only after successful authentication.
        let mut nonce = [0; 12];
        nonce[4..].copy_from_slice(&seq.to_be_bytes());
        let result = self
            .cipher
            .rx
            .cipher
            .decrypt(&nonce.into(), &data[8..])
            .map_err(|_| Auth)?;
        if age == 0 {
            self.cipher.rx.next = seq.checked_add(1).ok_or(Error::Replay)?;
            self.seen = self
                .seen
                .checked_shl((seq - next + 1).min(64) as u32)
                .unwrap_or(0)
                | 1;
        } else {
            self.seen |= 1 << (age - 1)
        }
        Ok(result)
    }
}
impl Keys {
    pub fn take_audio(&mut self) -> Option<(Cipher, Datagrams)> {
        self.audio.take()
    }
    pub fn peer(&self) -> DeviceId {
        self.peer
    }
    pub fn fingerprint(&self) -> Fingerprint {
        self.fp
    }
}
struct Direction {
    cipher: ChaCha20Poly1305,
    next: u64,
}
impl Direction {
    fn apply(&mut self, seq: u64, bytes: &[u8], aad: &[u8], seal: bool) -> Result<Vec<u8>, Error> {
        if seq < self.next || seq == u64::MAX || (seal && seq != self.next) {
            return Err(Error::Replay);
        }
        let mut n = [0; 12];
        n[4..].copy_from_slice(&seq.to_be_bytes());
        let p = Payload { msg: bytes, aad };
        let result = if seal {
            self.cipher.encrypt(&n.into(), p)
        } else {
            self.cipher.decrypt(&n.into(), p)
        }
        .map_err(|_| Auth)?;
        self.next = seq + 1;
        Ok(result)
    }
}
pub struct Cipher {
    tx: Direction,
    rx: Direction,
}
impl Cipher {
    pub fn send(&mut self, data: &[u8]) -> Result<Vec<u8>, Error> {
        let n = self.tx.next;
        let mut out = n.to_be_bytes().to_vec();
        out.extend(self.seal(n, data)?);
        Ok(out)
    }
    pub fn receive(&mut self, data: &[u8]) -> Result<Vec<u8>, Error> {
        let n = u64::from_be_bytes(*data.first_chunk().ok_or(Auth)?);
        self.open(n, &data[8..])
    }
}
impl SessionCipher for Cipher {
    fn seal(&mut self, n: u64, data: &[u8]) -> Result<Vec<u8>, Error> {
        self.tx.apply(n, data, &[], true)
    }
    fn open(&mut self, n: u64, data: &[u8]) -> Result<Vec<u8>, Error> {
        self.rx.apply(n, data, &[], false)
    }
}
impl SignalingCipher for Keys {
    fn wrap(&mut self, to: RouteToken, signal: Signal) -> Result<BlindEnvelope, Error> {
        let data = encode(&signal).map_err(|_| Auth)?;
        if data.len() > MAX_CONTROL_BYTES - 24 {
            return Err(Auth);
        }
        let seq = self.signal.tx.next;
        let mut ciphertext = seq.to_be_bytes().to_vec();
        ciphertext.extend(self.signal.tx.apply(seq, &data, &to.0, true)?);
        Ok(BlindEnvelope {
            destination: to,
            ciphertext,
        })
    }
    fn unwrap(&mut self, e: BlindEnvelope) -> Result<Signal, Error> {
        if !(24..=MAX_CONTROL_BYTES).contains(&e.ciphertext.len()) {
            return Err(Auth);
        }
        let seq = u64::from_be_bytes(*e.ciphertext.first_chunk().ok_or(Auth)?);
        let data = self
            .signal
            .rx
            .apply(seq, &e.ciphertext[8..], &e.destination.0, false)?;
        decode(&data).map_err(|_| Auth)
    }
}
