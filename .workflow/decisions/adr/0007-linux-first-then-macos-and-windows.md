# ADR-0007: Linux first, then macOS and Windows

Status: Accepted

## Context

Households run Linux, macOS, and Windows. Delivering a complete Linux product first avoids spreading early effort thin, but path syntax, case sensitivity, IPC transport, and service abstractions are expensive to retrofit if Linux assumptions leak into pure crates.

## Decision

1. **Linux first, then macOS and Windows:** each platform ships once it runs the whole product (daemon, backups, catalog, receiving, UI).
2. **Portable paths above the OS:** rules, catalogs, records, receives, and protocol messages use absolute `/`-separated paths with Windows drives as the first segment (`/C/Users/...`) and `~` for the user's home folder. Native path conversion lives only in shell crates.
3. **Case sensitivity is a device property:** each device records whether its filesystem is case-insensitive, guiding rule matching and collision reporting on receive.
4. **Report unrepresentable names:** filenames invalid on the target OS (such as `:` or `?` or reserved names on Windows) are reported during receive or restore, never silently renamed.
5. **Isolate OS code in `sietch-os`:** service integration (systemd, launchd, Windows service), power and metered-network state, desktop notifications, OS credential store, sleep inhibition, paths, and local IPC transport (Unix socket on Linux/macOS, named pipe on Windows) live only in `sietch-os`.
6. **Cross-platform CI from the start:** CI builds and tests portable crates on Linux, macOS, and Windows to catch Linux-only assumptions immediately.

## Rationale

Separating portable path semantics and confining OS calls to `sietch-os` lets Linux move quickly without creating costly cross-platform rewrites for macOS and Windows.

## Scope

Applies to `sietch-os`, `sietch-rules`, `sietch-walk`, `sietch-proto`, and CI workflows.

## Consequences

- Hooks require platform-appropriate shells (POSIX shell on Linux/macOS, PowerShell on Windows).
- Cross-platform restores preserve file contents and timestamps where platform-specific metadata differs.

## Related records

- [B-0005: macOS and Windows support](../../backlog.md#b-0005-macos-and-windows-support)
