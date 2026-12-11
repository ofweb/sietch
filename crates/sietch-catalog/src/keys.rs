//! The keys behind a record and a read key.
//!
//! A device's records are encrypted with a record key derived from its own
//! repository's master key, so whoever can read the repository can read
//! them, and signed with the device's signing key, which says who wrote
//! them. The device's encryption key, derived from the same seed, is what
//! other devices seal the passwords to their repositories to
//! ([ADR 0011](../../.workflow/decisions/adr/0011-devices-and-read-keys.md)).

use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use hkdf::Hkdf;
use sha2::Sha256;
use x25519_dalek::{PublicKey as X25519Public, StaticSecret};

/// What a device key file starts with, so a stray file isn't taken for one.
const KEY_FILE_HEADER: &str = "sietch device key v1";
/// What a published public key file starts with.
const PUBLIC_FILE_HEADER: &str = "sietch device public keys v2";
/// What a published join proof starts with.
const JOIN_FILE_HEADER: &str = "sietch join v2";
/// What a sealed message starts with.
const SEALED_MAGIC: &[u8; 8] = b"SIETCHS1";

/// Encrypts records. Every device that can open the repository derives the
/// same key, and it differs from every key restic uses, so a record can't be
/// passed off as a repository file or the other way round.
#[derive(Clone)]
pub struct RecordKey(XChaCha20Poly1305);

impl RecordKey {
    /// From the repository master key's bytes (restic's encryption key, then
    /// the MAC's `k` and `r`).
    pub fn derive(master_key: &[u8]) -> Self {
        let mut key = [0_u8; 32];
        Hkdf::<Sha256>::new(Some(b"sietch"), master_key)
            .expand(b"records v1", &mut key)
            .expect("32 bytes is a valid HKDF-SHA256 output length");
        Self(XChaCha20Poly1305::new(&key.into()))
    }

    pub(crate) const fn cipher(&self) -> &XChaCha20Poly1305 {
        &self.0
    }
}

impl std::fmt::Debug for RecordKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RecordKey(..)")
    }
}

/// A device's secret: the seed its signing and encryption keys and its
/// repository password are derived from. Kept in a file of its own, never
/// published.
#[derive(Clone)]
pub struct DeviceKey {
    signing: SigningKey,
    encryption: StaticSecret,
    seed: [u8; 32],
}

/// Checks a device's records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublicKey(VerifyingKey);

/// What other devices seal messages for a device to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncryptionKey(X25519Public);

/// The keys a device publishes, in `device.pub` and in invites.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublicKeys {
    pub signing: PublicKey,
    pub encryption: EncryptionKey,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum KeyError {
    #[error("not a sietch device key file")]
    NotAKeyFile,
    #[error("the key isn't 32 bytes of hex")]
    Malformed,
    #[error("it isn't sealed for this device, or was changed")]
    NotSealedForThis,
}

impl DeviceKey {
    /// From 32 random bytes.
    pub fn from_seed(seed: [u8; 32]) -> Self {
        let encryption = StaticSecret::from(derive(&seed, b"encryption key v1"));
        Self {
            signing: SigningKey::from_bytes(&seed),
            encryption,
            seed,
        }
    }

    pub fn public(&self) -> PublicKey {
        PublicKey(self.signing.verifying_key())
    }

    pub fn encryption(&self) -> EncryptionKey {
        EncryptionKey(X25519Public::from(&self.encryption))
    }

    pub fn public_keys(&self) -> PublicKeys {
        PublicKeys {
            signing: self.public(),
            encryption: self.encryption(),
        }
    }

    /// The password to this device's own repositories when the config
    /// names none. It depends only on the seed and the device id, so
    /// renaming or moving a destination doesn't lose it, and it never
    /// needs storing.
    pub fn repository_password(&self, device: &str) -> String {
        let mut info = b"repository password v1\0".to_vec();
        info.extend_from_slice(device.as_bytes());
        hex::encode(derive(&self.seed, &info))
    }

    /// The web UI's session cookie on this computer. Derived, so it
    /// survives the daemon restarting and never needs storing; a browser
    /// gets it by signing in with a one-time link.
    pub fn ui_session(&self) -> String {
        hex::encode(derive(&self.seed, b"web ui session v1"))
    }

    /// Opens what [`seal_to`] sealed to this device with the same
    /// `context`.
    pub fn unseal(&self, sealed: &[u8], context: &[u8]) -> Result<Vec<u8>, KeyError> {
        use chacha20poly1305::aead::{Aead, Payload};
        let rest = sealed
            .strip_prefix(SEALED_MAGIC.as_slice())
            .ok_or(KeyError::NotSealedForThis)?;
        if rest.len() < 32 + 24 {
            return Err(KeyError::NotSealedForThis);
        }
        let (ephemeral, rest) = rest.split_at(32);
        let (nonce, body) = rest.split_at(24);
        let ephemeral =
            X25519Public::from(<[u8; 32]>::try_from(ephemeral).expect("split at 32 bytes"));
        let own = X25519Public::from(&self.encryption);
        let shared = self.encryption.diffie_hellman(&ephemeral);
        let nonce: [u8; 24] = nonce.try_into().expect("split at 24 bytes");
        sealing_cipher(shared.as_bytes(), &ephemeral, &own)
            .decrypt(
                &nonce.into(),
                Payload {
                    msg: body,
                    aad: context,
                },
            )
            .map_err(|_| KeyError::NotSealedForThis)
    }

    /// The key file's text.
    pub fn to_file(&self) -> String {
        format!("{KEY_FILE_HEADER}\n{}\n", hex::encode(self.seed))
    }

    pub fn from_file(text: &str) -> Result<Self, KeyError> {
        let mut lines = text.lines();
        if lines.next() != Some(KEY_FILE_HEADER) {
            return Err(KeyError::NotAKeyFile);
        }
        Ok(Self::from_seed(parse_hex32(lines.next())?))
    }

    pub(crate) fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.signing.sign(message).to_bytes()
    }
}

fn derive(seed: &[u8; 32], info: &[u8]) -> [u8; 32] {
    let mut out = [0_u8; 32];
    Hkdf::<Sha256>::new(Some(b"sietch device"), seed)
        .expand(info, &mut out)
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    out
}

fn parse_hex32(text: Option<&str>) -> Result<[u8; 32], KeyError> {
    let mut bytes = [0_u8; 32];
    hex::decode_to_slice(text.unwrap_or_default().trim(), &mut bytes)
        .map_err(|_| KeyError::Malformed)?;
    Ok(bytes)
}

impl std::fmt::Debug for DeviceKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DeviceKey({})", self.public())
    }
}

impl PublicKey {
    pub fn from_bytes(bytes: &[u8; 32]) -> Result<Self, KeyError> {
        VerifyingKey::from_bytes(bytes)
            .map(Self)
            .map_err(|_| KeyError::Malformed)
    }

    pub fn to_bytes(self) -> [u8; 32] {
        self.0.to_bytes()
    }

    pub fn from_hex(text: &str) -> Result<Self, KeyError> {
        Self::from_bytes(&parse_hex32(Some(text))?)
    }

    pub(crate) fn verify(&self, message: &[u8], signature: &[u8; 64]) -> bool {
        self.0
            .verify(message, &Signature::from_bytes(signature))
            .is_ok()
    }
}

impl std::fmt::Display for PublicKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&hex::encode(self.0.to_bytes()))
    }
}

impl EncryptionKey {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(X25519Public::from(bytes))
    }

    pub fn to_bytes(self) -> [u8; 32] {
        self.0.to_bytes()
    }

    pub fn from_hex(text: &str) -> Result<Self, KeyError> {
        Ok(Self::from_bytes(parse_hex32(Some(text))?))
    }
}

impl std::fmt::Display for EncryptionKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&hex::encode(self.0.as_bytes()))
    }
}

impl PublicKeys {
    /// The text of the file a device publishes its keys in.
    pub fn to_file(&self) -> String {
        format!(
            "{PUBLIC_FILE_HEADER}\n{}\n{}\n",
            self.signing, self.encryption
        )
    }

    pub fn from_file(text: &str) -> Result<Self, KeyError> {
        let mut lines = text.lines();
        if lines.next() != Some(PUBLIC_FILE_HEADER) {
            return Err(KeyError::NotAKeyFile);
        }
        Ok(Self {
            signing: PublicKey::from_bytes(&parse_hex32(lines.next())?)?,
            encryption: EncryptionKey::from_bytes(parse_hex32(lines.next())?),
        })
    }
}

/// What a joining device publishes beside its public keys, so the device
/// that invited it knows the keys are the invited device's: an HMAC of the
/// device and its keys, keyed by the invite's one-time secret.
pub fn join_proof(secret: &[u8; 32], device: &str, keys: &PublicKeys) -> [u8; 32] {
    use hmac::Mac;
    join_mac(secret, device, keys)
        .finalize()
        .into_bytes()
        .into()
}

/// Whether `proof` is [`join_proof`]'s, compared in constant time.
pub fn join_proof_holds(secret: &[u8; 32], device: &str, keys: &PublicKeys, proof: &[u8]) -> bool {
    use hmac::Mac;
    join_mac(secret, device, keys).verify_slice(proof).is_ok()
}

/// The text of the file a joining device publishes its proof in.
pub fn join_file(proof: &[u8; 32]) -> String {
    format!("{JOIN_FILE_HEADER}\n{}\n", hex::encode(proof))
}

pub fn parse_join_file(text: &str) -> Result<[u8; 32], KeyError> {
    let mut lines = text.lines();
    if lines.next() != Some(JOIN_FILE_HEADER) {
        return Err(KeyError::NotAKeyFile);
    }
    let mut proof = [0_u8; 32];
    hex::decode_to_slice(lines.next().unwrap_or_default().trim(), &mut proof)
        .map_err(|_| KeyError::Malformed)?;
    Ok(proof)
}

fn join_mac(secret: &[u8; 32], device: &str, keys: &PublicKeys) -> hmac::Hmac<Sha256> {
    use hmac::{KeyInit as _, Mac};
    let mut mac =
        hmac::Hmac::<Sha256>::new_from_slice(secret).expect("HMAC takes a key of any length");
    mac.update(b"sietch join v2\0");
    mac.update(device.as_bytes());
    mac.update(b"\0");
    mac.update(&keys.signing.to_bytes());
    mac.update(&keys.encryption.to_bytes());
    mac
}

/// Seals `plaintext` so only the holder of `recipient`'s device key can
/// open it: an ephemeral X25519 key agreement, HKDF, and
/// XChaCha20-Poly1305 with `context` as associated data, so a sealed file
/// can't be moved to where it means something else.
///
/// The shell supplies the randomness: the ephemeral secret and the nonce.
pub fn seal_to(
    recipient: EncryptionKey,
    ephemeral: [u8; 32],
    nonce: [u8; 24],
    context: &[u8],
    plaintext: &[u8],
) -> Vec<u8> {
    use chacha20poly1305::aead::{Aead, Payload};
    let ephemeral = StaticSecret::from(ephemeral);
    let ephemeral_public = X25519Public::from(&ephemeral);
    let shared = ephemeral.diffie_hellman(&recipient.0);
    let cipher = sealing_cipher(shared.as_bytes(), &ephemeral_public, &recipient.0);
    let body = cipher
        .encrypt(
            &nonce.into(),
            Payload {
                msg: plaintext,
                aad: context,
            },
        )
        .expect("XChaCha20-Poly1305 encrypts any message that fits in memory");
    let mut sealed = Vec::with_capacity(SEALED_MAGIC.len() + 32 + 24 + body.len());
    sealed.extend_from_slice(SEALED_MAGIC);
    sealed.extend_from_slice(ephemeral_public.as_bytes());
    sealed.extend_from_slice(&nonce);
    sealed.extend_from_slice(&body);
    sealed
}

/// What a read key is sealed with as associated data: the repository's
/// owner and the reader, so a read key can't be passed off as another's.
pub fn read_key_context(owner: &str, reader: &str) -> Vec<u8> {
    [
        b"sietch read key v1\0",
        owner.as_bytes(),
        b"\0",
        reader.as_bytes(),
    ]
    .concat()
}

fn sealing_cipher(
    shared: &[u8; 32],
    ephemeral: &X25519Public,
    recipient: &X25519Public,
) -> XChaCha20Poly1305 {
    let mut info = Vec::with_capacity(64 + 14);
    info.extend_from_slice(b"sealed v1");
    info.extend_from_slice(ephemeral.as_bytes());
    info.extend_from_slice(recipient.as_bytes());
    let mut key = [0_u8; 32];
    Hkdf::<Sha256>::new(Some(b"sietch"), shared)
        .expand(&info, &mut key)
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    XChaCha20Poly1305::new(&key.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_file_round_trips() {
        let key = DeviceKey::from_seed([7; 32]);
        let text = key.to_file();
        assert!(text.starts_with("sietch device key v1\n"));
        let back = DeviceKey::from_file(&text).unwrap();
        assert_eq!(back.public(), key.public());
        assert!(matches!(
            DeviceKey::from_file("ssh-ed25519 AAAA"),
            Err(KeyError::NotAKeyFile)
        ));
        assert!(matches!(
            DeviceKey::from_file("sietch device key v1\nabc\n"),
            Err(KeyError::Malformed)
        ));
    }

    #[test]
    fn a_join_proof_binds_the_secret_the_device_and_its_keys() {
        let keys = DeviceKey::from_seed([1; 32]).public_keys();
        let other = DeviceKey::from_seed([2; 32]).public_keys();
        let swapped = PublicKeys {
            encryption: other.encryption,
            ..keys
        };
        let proof = join_proof(&[9; 32], "desk", &keys);
        assert_eq!(proof, join_proof(&[9; 32], "desk", &keys));
        assert_ne!(proof, join_proof(&[8; 32], "desk", &keys));
        assert_ne!(proof, join_proof(&[9; 32], "laptop", &keys));
        assert!(join_proof_holds(&[9; 32], "desk", &keys, &proof));
        assert!(!join_proof_holds(&[9; 32], "desk", &other, &proof));
        assert!(!join_proof_holds(&[9; 32], "desk", &swapped, &proof));
        assert!(!join_proof_holds(&[9; 32], "desk", &keys, &proof[..31]));
        assert_eq!(parse_join_file(&join_file(&proof)).unwrap(), proof);
        assert!(parse_join_file("sietch device public keys v2\n00\n").is_err());
    }

    #[test]
    fn public_keys_round_trip() {
        let keys = DeviceKey::from_seed([7; 32]).public_keys();
        let text = keys.to_file();
        assert!(text.starts_with("sietch device public keys v2\n"));
        assert_eq!(PublicKeys::from_file(&text).unwrap(), keys);
        assert_eq!(
            PublicKey::from_hex(&keys.signing.to_string()).unwrap(),
            keys.signing
        );
        assert_eq!(
            EncryptionKey::from_hex(&keys.encryption.to_string()).unwrap(),
            keys.encryption
        );
        assert_eq!(
            PublicKeys::from_file(&DeviceKey::from_seed([7; 32]).to_file()),
            Err(KeyError::NotAKeyFile)
        );
        assert_eq!(
            PublicKeys::from_file("sietch device public keys v2\nab\n"),
            Err(KeyError::Malformed)
        );
    }

    #[test]
    fn only_the_recipient_opens_a_sealed_message_in_its_context() {
        let desk = DeviceKey::from_seed([3; 32]);
        let laptop = DeviceKey::from_seed([4; 32]);
        let sealed = seal_to(
            desk.encryption(),
            [5; 32],
            [6; 24],
            b"laptop to desk",
            b"secret",
        );
        assert_eq!(desk.unseal(&sealed, b"laptop to desk").unwrap(), b"secret");
        assert_eq!(
            laptop.unseal(&sealed, b"laptop to desk"),
            Err(KeyError::NotSealedForThis)
        );
        assert_eq!(
            desk.unseal(&sealed, b"laptop to phone"),
            Err(KeyError::NotSealedForThis)
        );
        let mut changed = sealed.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert!(desk.unseal(&changed, b"laptop to desk").is_err());
        assert!(desk.unseal(&sealed[..40], b"laptop to desk").is_err());
        // A fresh ephemeral key each time: the same message seals differently.
        assert_ne!(
            sealed,
            seal_to(
                desk.encryption(),
                [7; 32],
                [6; 24],
                b"laptop to desk",
                b"secret"
            )
        );
    }

    #[test]
    fn the_repository_password_is_the_devices_own() {
        let key = DeviceKey::from_seed([1; 32]);
        let password = key.repository_password("laptop");
        assert_eq!(password.len(), 64);
        assert_eq!(
            password,
            DeviceKey::from_seed([1; 32]).repository_password("laptop")
        );
        assert_ne!(password, key.repository_password("desk"));
        assert_ne!(
            password,
            DeviceKey::from_seed([2; 32]).repository_password("laptop")
        );
        // Not the seed, nor anything published.
        assert!(!key.to_file().contains(&password));
        assert!(!key.public_keys().to_file().contains(&password));
    }

    #[test]
    fn record_keys_depend_on_the_master_key() {
        use chacha20poly1305::aead::Aead;
        let nonce = [1_u8; 24].into();
        let seal = |key: &RecordKey| key.cipher().encrypt(&nonce, &b"x"[..]).unwrap();
        let a = RecordKey::derive(&[1; 64]);
        assert_eq!(seal(&a), seal(&RecordKey::derive(&[1; 64])));
        assert_ne!(seal(&a), seal(&RecordKey::derive(&[2; 64])));
    }
}
