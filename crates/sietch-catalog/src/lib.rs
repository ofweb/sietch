//! The catalog's pure parts: the record format devices publish their shared
//! rows in, the keys that seal them, and how a run's file versions follow
//! from its snapshot ([ADR 0006](../../.workflow/decisions/adr/0006-shared-state-as-sqlite-records.md)).
//!
//! No I/O: the shell supplies randomness (nonces, new keys), the repository's
//! master key, and the files.

mod compare;
mod diff;
mod keys;
mod peers;
mod receive;
mod record;
mod safety;

pub use compare::{Differs, compare};
pub use diff::{ContentHash, Counts, Current, FileChanges, FileKind, Listed, diff};
pub use keys::{
    DeviceKey, EncryptionKey, KeyError, PublicKey, PublicKeys, RecordKey, join_file, join_proof,
    join_proof_holds, parse_join_file, read_key_context, seal_to,
};
pub use peers::{Peer, Removed, Trusted, trust};
pub use receive::{Held, InTheWay, OnDisk, Step, Wanted, steps};
pub use record::{
    CHECKPOINT_EVERY, ChainHash, Header, Kind, NONCE_LEN, RecordError, file_name, is_checkpoint,
    open, parse_file_name, seal,
};
pub use safety::{Hold, HoldRule, hold};
