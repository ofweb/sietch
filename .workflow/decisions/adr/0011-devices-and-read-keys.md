# ADR-0011: Devices, pairing and read keys

Status: Accepted

## Context

Sharing one repository password across every device meant a lost laptop exposed every device's backups and could not be revoked, while trusting keys on first sight allowed any writer to inject records. Sietch has no accounts or administrator role: every computer owns its own backups, pairs cleanly without copying passwords, reads peers' backups offline, and can revoke a lost computer.

## Decision

1. **One repository per device per destination:** device `d`'s repository lives at `<dest>/<d>/`, and its metadata lives at `<dest>/sietch/<d>/` (`device.pub` with Ed25519 signing and X25519 encryption public keys, signed records, `join` proof during pairing, and `readers/<reader>` sealed read keys). `sietch` is a reserved ID.
2. **Device-key password derivation:** `device.key` (32-byte seed) derives the signing key, encryption key, and default per-destination repository passwords via HKDF-SHA256. Explicit `password` secret references override the derived password. `sietch dest password <dest>` outputs the password for plain `restic` or recovery backup.
3. **Owner-encrypted records:** record keys derive from the owning device's repository master key, so peers open a device's repository using their sealed read key before reading its records.
4. **Invite-and-join pairing:** `sietch invite <device>` writes a `0600` TOML invite containing the target device ID, inviter public keys, a random 32-byte secret, and destinations (without passwords). `sietch join` pins the inviter's keys and publishes an HMAC-SHA256 `join` proof (`"sietch join v2\0" || device || "\0" || signing_key || encryption_key`). The inviter verifies in constant time, adds the peer row, and discards the secret.
5. **Peer-list trust graph:** each device trusts itself, its pinned inviter, and breadth-first peers listed by trusted devices (nearest listing wins). Unpaired devices' records are ignored.
6. **Sealed read keys:** for each trusted peer, a device creates a random 32-byte restic key in its own repositories and seals it in `readers/<reader>` using ephemeral X25519 + HKDF-SHA256 + XChaCha20-Poly1305 with AAD `"sietch read key v1\0" || owner || "\0" || reader`.
7. **Revocation:** `sietch devices rm` marks a peer removed at its last applied record; any trusted device's removal applies everywhere at the earliest reported point. Peers delete the removed device's restic keys and `readers/` files while retaining historical records up to removal.
8. **Own settings and cleanup:** each device publishes its config files read-only (`config_file` rows) and cleans up and checks only its own repositories. Staleness is pure (`sietch-sched`): devices stale after 2 days (idle devices emit a record every 6 hours), scheduled plans stale 1 day overdue.

## Rationale

Per-device repositories with sealed read keys and peer-list trust remove any single administrator bottleneck, keep devices isolated in normal operation, and allow any surviving device to revoke a lost computer.

## Scope

Applies to device keys, `invite`/`join`/`devices`, repository layout, read keys, cross-device restore, and record schema 2+.

## Consequences

- Cross-device deduplication does not occur across separate repositories.
- Because restic keys unlock an unchanging master key, revoking a previously paired device stops future access via its key but cannot erase master keys a compromised device already copied.

## Related records

- [ADR-0006: Shared state as SQLite session records](0006-shared-state-as-sqlite-records.md)
- [ADR-0010: Records, device keys and sync](0010-records-keys-and-sync.md)
- [B-0003: Guided destination onboarding](../../features/B-0003/brief.md)
