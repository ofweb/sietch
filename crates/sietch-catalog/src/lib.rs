//! The catalog's pure parts: the record format devices publish their shared
//! rows in, the keys that seal them, and how a run's file versions follow
//! from its snapshot ([ADR 0006](../../docs/adr/0006-shared-state-as-sqlite-records.md)).
//!
//! No I/O: the shell supplies randomness (nonces, new keys), the repository's
//! master key, and the files.

mod diff;
mod keys;
mod members;
mod record;

pub use diff::{ContentHash, Counts, Current, FileChanges, FileKind, Listed, diff};
pub use keys::{
    DeviceKey, KeyError, PublicKey, RecordKey, join_file, join_proof, join_proof_holds,
    parse_join_file,
};
pub use members::{ConfigEdit, Member, Removed, Setup, Trust, effective_config};
pub use record::{
    CHECKPOINT_EVERY, ChainHash, Header, Kind, NONCE_LEN, RecordError, file_name, is_checkpoint,
    open, parse_file_name, seal,
};
