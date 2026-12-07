//! The two keys behind a record: the setup's record key, derived from the
//! repository's master key, which encrypts; and the device's signing key,
//! which says who wrote it.

use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use hkdf::Hkdf;
use sha2::Sha256;

/// What a device key file starts with, so a stray file isn't taken for one.
const KEY_FILE_HEADER: &str = "sietch device key v1";
/// What a published public key starts with.
const PUBLIC_FILE_HEADER: &str = "sietch device public key v1";
/// What a published join proof starts with.
const JOIN_FILE_HEADER: &str = "sietch join v1";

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

/// A device's signing key. Kept in a file of its own, never published.
#[derive(Clone)]
pub struct DeviceKey(SigningKey);

/// Checks a device's records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublicKey(VerifyingKey);

#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("not a sietch device key file")]
    NotAKeyFile,
    #[error("the key isn't 32 bytes of hex")]
    Malformed,
}

impl DeviceKey {
    /// From 32 random bytes.
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self(SigningKey::from_bytes(&seed))
    }

    pub fn public(&self) -> PublicKey {
        PublicKey(self.0.verifying_key())
    }

    /// The key file's text.
    pub fn to_file(&self) -> String {
        format!("{KEY_FILE_HEADER}\n{}\n", hex::encode(self.0.to_bytes()))
    }

    pub fn from_file(text: &str) -> Result<Self, KeyError> {
        let mut lines = text.lines();
        if lines.next() != Some(KEY_FILE_HEADER) {
            return Err(KeyError::NotAKeyFile);
        }
        let mut seed = [0_u8; 32];
        hex::decode_to_slice(lines.next().unwrap_or_default().trim(), &mut seed)
            .map_err(|_| KeyError::Malformed)?;
        Ok(Self::from_seed(seed))
    }

    pub(crate) fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.0.sign(message).to_bytes()
    }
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

    /// The text of the file a device publishes its key in.
    pub fn to_file(self) -> String {
        format!("{PUBLIC_FILE_HEADER}\n{self}\n")
    }

    pub fn from_file(text: &str) -> Result<Self, KeyError> {
        let mut lines = text.lines();
        if lines.next() != Some(PUBLIC_FILE_HEADER) {
            return Err(KeyError::NotAKeyFile);
        }
        let mut bytes = [0_u8; 32];
        hex::decode_to_slice(lines.next().unwrap_or_default().trim(), &mut bytes)
            .map_err(|_| KeyError::Malformed)?;
        Self::from_bytes(&bytes)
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

/// What a joining device publishes beside its public key, so the
/// administrator knows the key is the invited device's: an HMAC of the
/// device and its key, keyed by the invite's one-time secret.
pub fn join_proof(secret: &[u8; 32], device: &str, key: PublicKey) -> [u8; 32] {
    use hmac::Mac;
    join_mac(secret, device, key).finalize().into_bytes().into()
}

/// Whether `proof` is [`join_proof`]'s, compared in constant time.
pub fn join_proof_holds(secret: &[u8; 32], device: &str, key: PublicKey, proof: &[u8]) -> bool {
    use hmac::Mac;
    join_mac(secret, device, key).verify_slice(proof).is_ok()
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

fn join_mac(secret: &[u8; 32], device: &str, key: PublicKey) -> hmac::Hmac<Sha256> {
    use hmac::{KeyInit as _, Mac};
    let mut mac =
        hmac::Hmac::<Sha256>::new_from_slice(secret).expect("HMAC takes a key of any length");
    mac.update(b"sietch join v1\0");
    mac.update(device.as_bytes());
    mac.update(b"\0");
    mac.update(&key.to_bytes());
    mac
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
    fn a_join_proof_binds_the_secret_the_device_and_its_key() {
        let key = DeviceKey::from_seed([1; 32]).public();
        let other = DeviceKey::from_seed([2; 32]).public();
        let proof = join_proof(&[9; 32], "desk", key);
        assert_eq!(proof, join_proof(&[9; 32], "desk", key));
        assert_ne!(proof, join_proof(&[8; 32], "desk", key));
        assert_ne!(proof, join_proof(&[9; 32], "laptop", key));
        assert_ne!(proof, join_proof(&[9; 32], "desk", other));
        assert!(join_proof_holds(&[9; 32], "desk", key, &proof));
        assert!(!join_proof_holds(&[9; 32], "desk", other, &proof));
        assert!(!join_proof_holds(&[9; 32], "desk", key, &proof[..31]));
        assert_eq!(parse_join_file(&join_file(&proof)).unwrap(), proof);
        assert!(parse_join_file("sietch device public key v1\n00\n").is_err());
    }

    #[test]
    fn a_public_key_file_round_trips() {
        let public = DeviceKey::from_seed([7; 32]).public();
        let text = public.to_file();
        assert!(text.starts_with("sietch device public key v1\n"));
        assert_eq!(PublicKey::from_file(&text).unwrap(), public);
        assert!(matches!(
            PublicKey::from_file(&DeviceKey::from_seed([7; 32]).to_file()),
            Err(KeyError::NotAKeyFile)
        ));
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
