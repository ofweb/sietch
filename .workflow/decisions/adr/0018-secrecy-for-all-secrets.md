# ADR-0018: Use `secrecy` for all in-memory secrets

Status: Accepted

## Context

Sietch handles many sensitive values in memory: repository passwords, device and read keys, OAuth client secrets and refresh tokens, password-manager bootstrap tokens, ping URLs, and plugin credentials. Previously, `sietch-secrets` maintained a custom `Secret(Arc<Zeroizing<String>>)` wrapper, while several callers in `sietch-daemon`, `sietch-repo`, and `sietch-catalog` passed raw `String` values across boundaries. As onboarding, OS credential sealing, host-captured diagnostics, and plugins expand, accidental formatting, logging, or serialization of a secret value becomes a critical risk.

## Decision

1. **Use [`secrecy`](https://docs.rs/secrecy/latest/secrecy/) (`SecretString` and `SecretBox<T>`) for all secrets across the workspace**, replacing custom `zeroize::Zeroizing` secret wrappers and raw `String` or byte-buffer secret fields.
2. **Expose secret values only at the immediate sink** (such as passing a password into `rustic_core`, writing to a worker stdin pipe, sending an OAuth token exchange body, or piping into `systemd-creds`) via explicit `.expose_secret()` calls.
3. **Forbid `Display` and accidental `Serialize` on secret types:** secrets never derive `Serialize` or `Display` directly, relying on `secrecy`'s redacted `Debug` output and explicit exposure boundaries.
4. **Keep `SecretRef` distinct from secret values:** config and protocol references remain `sietch_types::SecretRef`; resolved values always stay wrapped in `secrecy` types until consumed.

## Rationale

`secrecy` is a small, well-audited, `no_std`-compatible crate (Apache-2.0/MIT, compatible with AGPL-3.0-or-later and `wasm32-unknown-unknown`) built on `zeroize`. Standardizing on `SecretString` and `SecretBox<T>` removes hand-rolled wrappers, makes every secret access auditable by searching for `expose_secret`, zeroizes memory on drop, and prevents accidental leaks into diagnostic logs or serialized protocol messages.

## Scope

Applies to all Rust crates in the workspace (`sietch-secrets`, `sietch-daemon`, `sietch-repo`, `sietch-catalog`, `sietch-cli`, `sietch-os`, and future plugin host crates).

## Consequences

- Existing `sietch_secrets::Secret` usages and raw `String` secret fields (such as `DriveSettings`, worker stdin payloads, and in-memory OAuth sign-in tokens) migrate to `secrecy::SecretString` / `SecretBox<T>`.
- `Cargo.toml` adds `secrecy` as a workspace dependency.
- Code reviews can mechanically verify secret handling by auditing `.expose_secret()` call sites.

## Related records

- [PDR-0002: Secret store control and redacted diagnostics](../pdr/0002-secret-store-control-and-redacted-diagnostics.md)
- [B-0002: Native OS credential store and secret-provider onboarding](../../features/B-0002/brief.md)
- [B-0003: Guided destination onboarding](../../features/B-0003/brief.md)
- [B-0004: WASM plugin host, B2, and third-party plugins](../../features/B-0004/brief.md)
