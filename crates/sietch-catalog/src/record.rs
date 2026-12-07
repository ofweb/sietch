//! A record: one device's changes to its shared rows, as a file nobody
//! changes once it's written.
//!
//! ```text
//! header      magic "SIETCHR1", format, schema, kind, sequence, time,
//!             hash of the previous record, device       (plaintext)
//! nonce       24 random bytes
//! body        XChaCha20-Poly1305 under the record key, the header as
//!             associated data
//! signature   Ed25519 by the device, over everything before it
//! ```
//!
//! The header stays readable so a reader can tell which records it needs
//! before it decrypts anything. Encrypting with the header as associated
//! data and signing it binds it to the body.

use chacha20poly1305::XNonce;
use chacha20poly1305::aead::{Aead, Payload};
use sha2::{Digest, Sha256};
use sietch_types::{DeviceId, UnixTime};

use crate::keys::{DeviceKey, PublicKey, RecordKey};

const MAGIC: &[u8; 8] = b"SIETCHR1";
const FORMAT: u16 = 1;
pub const NONCE_LEN: usize = 24;
const SIGNATURE_LEN: usize = 64;

/// Every this many records, a device publishes a checkpoint.
pub const CHECKPOINT_EVERY: u64 = 20;

/// What a record's body holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// The changes since the record before.
    Delta,
    /// All the device's rows: applying it replaces them, wherever the reader
    /// was. A new reader starts from the latest one.
    Checkpoint,
}

impl Kind {
    const fn byte(self) -> u8 {
        match self {
            Self::Delta => 1,
            Self::Checkpoint => 2,
        }
    }
}

/// Links each record to the one before, so a reader notices one left out,
/// replayed or swapped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ChainHash(pub [u8; 32]);

impl ChainHash {
    /// Before a device's first record.
    pub const NONE: Self = Self([0; 32]);
}

impl std::fmt::Display for ChainHash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&hex::encode(self.0))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// The version of the shared tables the body was written for.
    pub schema: u32,
    pub kind: Kind,
    pub device: DeviceId,
    /// From 1, one more for each record the device writes.
    pub sequence: u64,
    pub created_at: UnixTime,
    /// The chain hash of the device's record before this one.
    pub previous: ChainHash,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RecordError {
    #[error("not a sietch record")]
    NotARecord,
    #[error("the record is cut short")]
    Truncated,
    #[error("record format {0} is newer than this sietch knows; update sietch")]
    NewerFormat(u16),
    #[error("the record's header is damaged: {0}")]
    BadHeader(&'static str),
    #[error("the record's signature doesn't match its device's key")]
    BadSignature,
    #[error("the record can't be decrypted with this destination's key")]
    Undecryptable,
    #[error("the record says it is {found}, but it was found as {expected}")]
    Misplaced { expected: String, found: String },
}

impl Header {
    fn encode(&self) -> Vec<u8> {
        let device = self.device.as_str().as_bytes();
        let mut out = Vec::with_capacity(8 + 2 + 4 + 1 + 8 + 8 + 32 + 1 + device.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&FORMAT.to_be_bytes());
        out.extend_from_slice(&self.schema.to_be_bytes());
        out.push(self.kind.byte());
        out.extend_from_slice(&self.sequence.to_be_bytes());
        out.extend_from_slice(&self.created_at.as_secs().to_be_bytes());
        out.extend_from_slice(&self.previous.0);
        let len = u8::try_from(device.len()).expect("device ids are short");
        out.push(len);
        out.extend_from_slice(device);
        out
    }

    /// Reads a header, and how many bytes it took.
    fn decode(bytes: &[u8]) -> Result<(Self, usize), RecordError> {
        let mut at = Reader { bytes, at: 0 };
        if bytes.len() >= MAGIC.len() && &bytes[..MAGIC.len()] != MAGIC {
            return Err(RecordError::NotARecord);
        }
        at.take(MAGIC.len())?;
        let format = u16::from_be_bytes(at.array()?);
        if format != FORMAT {
            return Err(RecordError::NewerFormat(format));
        }
        let schema = u32::from_be_bytes(at.array()?);
        let kind = match at.array::<1>()?[0] {
            1 => Kind::Delta,
            2 => Kind::Checkpoint,
            _ => return Err(RecordError::BadHeader("unknown kind")),
        };
        let sequence = u64::from_be_bytes(at.array()?);
        let created_at = UnixTime::from_secs(i64::from_be_bytes(at.array()?));
        let previous = ChainHash(at.array()?);
        let len = usize::from(at.array::<1>()?[0]);
        let device = std::str::from_utf8(at.take(len)?)
            .ok()
            .and_then(|id| DeviceId::new(id).ok())
            .ok_or(RecordError::BadHeader("bad device id"))?;
        Ok((
            Self {
                schema,
                kind,
                device,
                sequence,
                created_at,
                previous,
            },
            at.at,
        ))
    }

    /// The chain hash of the record with this header and `body`: the next
    /// record's `previous`.
    pub fn chain(&self, body: &[u8]) -> ChainHash {
        let mut hash = Sha256::new();
        hash.update(self.encode());
        hash.update(body);
        ChainHash(hash.finalize().into())
    }

    /// Checks the record is the one its file name says.
    pub fn expect(&self, device: &DeviceId, sequence: u64, kind: Kind) -> Result<(), RecordError> {
        if self.device != *device || self.sequence != sequence || self.kind != kind {
            return Err(RecordError::Misplaced {
                expected: describe(device, sequence, kind),
                found: describe(&self.device, self.sequence, self.kind),
            });
        }
        Ok(())
    }
}

fn describe(device: &DeviceId, sequence: u64, kind: Kind) -> String {
    let kind = match kind {
        Kind::Delta => "record",
        Kind::Checkpoint => "checkpoint",
    };
    format!("{device}'s {kind} {sequence}")
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], RecordError> {
        let end = self.at.checked_add(len).ok_or(RecordError::Truncated)?;
        let taken = self.bytes.get(self.at..end).ok_or(RecordError::Truncated)?;
        self.at = end;
        Ok(taken)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], RecordError> {
        Ok(self.take(N)?.try_into().expect("took N bytes"))
    }
}

/// The record's file: `<sequence>.rec`, or `<sequence>.checkpoint.rec`, the
/// sequence zero-padded so listing order is sequence order.
pub fn file_name(sequence: u64, kind: Kind) -> String {
    match kind {
        Kind::Delta => format!("{sequence:016}.rec"),
        Kind::Checkpoint => format!("{sequence:016}.checkpoint.rec"),
    }
}

/// The sequence and kind a file name says; `None` for other files.
pub fn parse_file_name(name: &str) -> Option<(u64, Kind)> {
    let (sequence, kind) = if let Some(sequence) = name.strip_suffix(".checkpoint.rec") {
        (sequence, Kind::Checkpoint)
    } else {
        (name.strip_suffix(".rec")?, Kind::Delta)
    };
    if sequence.len() != 16 || !sequence.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((sequence.parse().ok()?, kind))
}

/// Whether the record numbered `sequence` is a checkpoint: the first one,
/// and then one every [`CHECKPOINT_EVERY`].
pub fn is_checkpoint(sequence: u64, last_checkpoint: Option<u64>) -> bool {
    match last_checkpoint {
        None => true,
        Some(last) => sequence >= last + CHECKPOINT_EVERY,
    }
}

/// Encrypts and signs a record. `nonce` must be fresh random bytes.
pub fn seal(
    header: &Header,
    body: &[u8],
    key: &RecordKey,
    signer: &DeviceKey,
    nonce: [u8; NONCE_LEN],
) -> Vec<u8> {
    let mut out = header.encode();
    let encrypted = key
        .cipher()
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: body,
                aad: &out,
            },
        )
        .expect("XChaCha20-Poly1305 encrypts any length a record has");
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&encrypted);
    let signature = signer.sign(&out);
    out.extend_from_slice(&signature);
    out
}

/// Checks a record's signature against its device's key, and decrypts it.
/// The caller checks it is the record it expected ([`Header::expect`]) and
/// that it follows the one before ([`Header::previous`]).
pub fn open(
    bytes: &[u8],
    key: &RecordKey,
    signer: &PublicKey,
) -> Result<(Header, Vec<u8>), RecordError> {
    let (header, header_len) = Header::decode(bytes)?;
    if bytes.len() < header_len + NONCE_LEN + SIGNATURE_LEN {
        return Err(RecordError::Truncated);
    }
    let (signed, signature) = bytes.split_at(bytes.len() - SIGNATURE_LEN);
    let signature: [u8; SIGNATURE_LEN] = signature.try_into().expect("split at its length");
    if !signer.verify(signed, &signature) {
        return Err(RecordError::BadSignature);
    }
    let (header_bytes, rest) = signed.split_at(header_len);
    let (nonce, encrypted) = rest.split_at(NONCE_LEN);
    let nonce: [u8; NONCE_LEN] = nonce.try_into().expect("split at its length");
    let body = key
        .cipher()
        .decrypt(
            &XNonce::from(nonce),
            Payload {
                msg: encrypted,
                aad: header_bytes,
            },
        )
        .map_err(|_| RecordError::Undecryptable)?;
    Ok((header, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str) -> DeviceId {
        DeviceId::new(id).unwrap()
    }

    fn header(sequence: u64, previous: ChainHash) -> Header {
        Header {
            schema: 1,
            kind: Kind::Delta,
            device: device("laptop"),
            sequence,
            created_at: UnixTime::from_secs(1_767_571_200),
            previous,
        }
    }

    struct Keys {
        record: RecordKey,
        signer: DeviceKey,
    }

    fn keys() -> Keys {
        Keys {
            record: RecordKey::derive(&[9; 64]),
            signer: DeviceKey::from_seed([3; 32]),
        }
    }

    #[test]
    fn a_sealed_record_opens() {
        let keys = keys();
        let header = header(1, ChainHash::NONE);
        let sealed = seal(
            &header,
            b"patchset",
            &keys.record,
            &keys.signer,
            [5; NONCE_LEN],
        );
        // The body isn't readable in the file.
        assert!(!sealed.windows(8).any(|w| w == b"patchset"));
        let (opened, body) = open(&sealed, &keys.record, &keys.signer.public()).unwrap();
        assert_eq!(opened, header);
        assert_eq!(body, b"patchset");
        opened.expect(&device("laptop"), 1, Kind::Delta).unwrap();
    }

    #[test]
    fn any_changed_byte_is_noticed() {
        let keys = keys();
        let sealed = seal(
            &header(4, ChainHash([8; 32])),
            b"some rows",
            &keys.record,
            &keys.signer,
            [5; NONCE_LEN],
        );
        for at in 0..sealed.len() {
            let mut tampered = sealed.clone();
            tampered[at] ^= 0x40;
            assert!(
                open(&tampered, &keys.record, &keys.signer.public()).is_err(),
                "a change at byte {at} went unnoticed"
            );
        }
        assert_eq!(
            open(
                &sealed[..sealed.len() - 1],
                &keys.record,
                &keys.signer.public()
            ),
            Err(RecordError::BadSignature)
        );
        assert_eq!(
            open(&sealed[..20], &keys.record, &keys.signer.public()),
            Err(RecordError::Truncated)
        );
        assert_eq!(
            open(
                b"PK\x03\x04 a zip file",
                &keys.record,
                &keys.signer.public()
            ),
            Err(RecordError::NotARecord)
        );
    }

    #[test]
    fn another_device_or_destination_key_is_refused() {
        let keys = keys();
        let sealed = seal(
            &header(1, ChainHash::NONE),
            b"x",
            &keys.record,
            &keys.signer,
            [0; 24],
        );
        let other = DeviceKey::from_seed([4; 32]).public();
        assert_eq!(
            open(&sealed, &keys.record, &other),
            Err(RecordError::BadSignature)
        );
        assert_eq!(
            open(&sealed, &RecordKey::derive(&[1; 64]), &keys.signer.public()),
            Err(RecordError::Undecryptable)
        );
    }

    #[test]
    fn a_record_under_another_name_is_refused() {
        let opened = header(3, ChainHash::NONE);
        let err = opened
            .expect(&device("laptop"), 5, Kind::Delta)
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "the record says it is laptop's record 3, but it was found as laptop's record 5"
        );
        assert!(
            opened
                .expect(&device("laptop"), 3, Kind::Checkpoint)
                .is_err()
        );
        assert!(opened.expect(&device("desktop"), 3, Kind::Delta).is_err());
    }

    #[test]
    fn the_chain_covers_the_previous_record_and_the_body() {
        let first = header(1, ChainHash::NONE);
        let link = first.chain(b"a");
        assert_ne!(link, first.chain(b"b"));
        assert_ne!(link, header(1, ChainHash([1; 32])).chain(b"a"));
        let second = header(2, link);
        assert_ne!(second.chain(b"a"), link);
    }

    #[test]
    fn file_names_sort_by_sequence() {
        assert_eq!(file_name(7, Kind::Delta), "0000000000000007.rec");
        assert_eq!(
            file_name(21, Kind::Checkpoint),
            "0000000000000021.checkpoint.rec"
        );
        assert_eq!(
            parse_file_name("0000000000000007.rec"),
            Some((7, Kind::Delta))
        );
        assert_eq!(
            parse_file_name("0000000000000021.checkpoint.rec"),
            Some((21, Kind::Checkpoint))
        );
        for other in [
            "7.rec",
            "000000000000000x.rec",
            "0000000000000007.tmp",
            ".0000000000000007.rec.1-0.tmp",
        ] {
            assert_eq!(parse_file_name(other), None, "{other}");
        }
        let mut names = [
            file_name(10, Kind::Delta),
            file_name(9, Kind::Checkpoint),
            file_name(100, Kind::Delta),
        ];
        names.sort();
        let order: Vec<_> = names
            .iter()
            .map(|n| parse_file_name(n).unwrap().0)
            .collect();
        assert_eq!(order, [9, 10, 100]);
    }

    #[test]
    fn checkpoints_come_first_and_then_every_so_often() {
        assert!(is_checkpoint(1, None));
        assert!(!is_checkpoint(2, Some(1)));
        assert!(!is_checkpoint(20, Some(1)));
        assert!(is_checkpoint(21, Some(1)));
        // A rebuilt device that has lost track writes one at once.
        assert!(is_checkpoint(57, None));
    }
}
