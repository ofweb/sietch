# ADR-0010: Records, device keys and sync

Status: Accepted

## Context

[ADR-0006](0006-shared-state-as-sqlite-records.md) established SQLite session patchsets as immutable records. Implementing catalog and status sync required fixing device identity, key storage, the exact encrypted record wire format, checkpoint cadence, and crash/rebuild safety across the daemon and worker processes.

## Decision

1. **Device identity:** `[device] id` in config, defaulting to the sanitized first hostname label; changing it starts a new device stream.
2. **Device key (`device.key`):** a 32-byte Ed25519 seed in `<config dir>/device.key` (mode `0600`), kept with config so deleting runtime data preserves device identity. It is the one secret sietch writes to disk.
3. **Record wire format:** stored at `sietch/<device>/<sequence:016>.rec` (or `.checkpoint.rec`):
   - header: magic `"SIETCHR1"`, format `u16 = 1`, schema `u32`, kind `u8` (1 delta, 2 checkpoint), sequence `u64`, `created_at` `i64`, 32-byte previous chain hash, device length and bytes;
   - 24-byte random nonce;
   - XChaCha20-Poly1305 ciphertext of the zstd-compressed patchset with the header as AAD, keyed via HKDF-SHA256 (`salt = "sietch"`, `info = "records v1"`) from the repository master key;
   - Ed25519 signature over header, nonce, and ciphertext.
   The chain hash is SHA-256 of the header and compressed patchset, so it matches across destinations despite distinct keys and nonces. Readers verify signature, decryption, and filename-to-header match.
4. **Checkpoints:** written at sequence 0 and every 20 records as patchsets of inserts covering all of the device's rows, allowing new readers to start cleanly or jump gaps.
5. **Local bookkeeping in `shared.db`:** unrecorded tables (`position`, `outbox`) track each device's applied sequence/hash and this device's unpublished records since the last checkpoint. Plan history lives in `shared.db` so `sietch status` survives rebuilds.
6. **Serialized multi-process commits:** both worker runs and daemon status updates commit through one SQLite write-locked `commit` path so sequences never fork.
7. **Sync passes and safety:** one sync pass runs off-core at startup, after jobs and `dest init`, every 10 minutes, and on `sietch sync`. It applies other devices' records in order first, then publishes missing outbox records without overwriting conflicting existing records. Jobs wait until a device knows its own stream position from at least one reachable destination.

*(Per-device repository layout, peer-list trust, and sealed read keys superseded M4's first-sight trust and single-repo layout in [ADR-0011](0011-devices-and-read-keys.md).)*

## Rationale

Exact wire framing, chain hashes, and write-locked commits guarantee tamper detection, cross-destination consistency, and full catalog rebuild from storage alone.

## Scope

Applies to `sietch-store`, `sietch-catalog`, and daemon/worker sync paths.

## Consequences

- Deleting `$XDG_DATA_HOME/sietch` and running `sietch sync` rebuilds catalog and status identically.
- Losing `device.key` prevents continuing the same device's signed record stream.

## Related records

- [ADR-0006: Shared state as SQLite session records](0006-shared-state-as-sqlite-records.md)
- [ADR-0011: Devices, pairing and read keys](0011-devices-and-read-keys.md)
