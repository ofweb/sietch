# ADR-0008: Every destination is a storage plugin

Status: Accepted

## Context

`rustic_backend` bundles OpenDAL (~250 extra crates), while cloud providers each have distinct authentication flows, add-only key semantics, and rate-limit quirks. Meanwhile, `rustic_core` only needs a small set of path operations, and password managers are already modeled as WASM plugins.

## Decision

1. **One storage interface:** every destination—local folders included—names a `plugin` and its settings in `sietch.toml`. `sietch-repo` adapts a single storage trait to `rustic_core`'s backend interface, mapping restic repository paths and `sietch/` records to path operations.
2. **WASM `storage` plugin world:** storage plugins compile as WASM components exporting streaming path operations: `list(prefix)`, `read(path, range?)`, `write(path, stream)`, `remove(path)` (may refuse under add-only keys), `create()`, and `info()` (add-only capability and space used).
3. **Host-mediated capabilities only:** storage plugins access the network, secrets, and interactive browser/CLI sign-in strictly through host-granted capabilities (`http`, `secrets`, `sign-in`, `command`).
4. **Shipped plugins:** `b2`, `gdrive`, and `local` are shipped in the binary. `local` and `gdrive` implement the native Rust trait until the WASM plugin host lands; `local` moves to WASM only if measured streaming throughput keeps up. An `rclone` plugin can cover other backends via `command`.
5. **Add-only verification:** plugins report through `info()` whether configured credentials can delete; sietch warns when a device holds keys capable of permanent deletion.

## Rationale

A minimal streaming storage contract removes ~250 OpenDAL crates, gives each provider bespoke retry/auth/add-only handling, and lets third-party storage backends plug in cleanly under capability isolation.

## Scope

Applies to `sietch-repo`, `sietch-config`, destination commands, and the WASM plugin host (`B-0004`).

## Consequences

- Pack files stream through the plugin boundary without buffering whole packs in plugin memory.
- Local folders cannot enforce add-only semantics and do not defend against ransomware on their own.

## Related records

- [ADR-0005: Storage through rustic_core](0005-storage-through-rustic.md)
- [ADR-0012: Google Drive as a destination](0012-google-drive.md)
- [B-0004: WASM plugin host, B2, and third-party plugins](../../features/B-0004/brief.md)
