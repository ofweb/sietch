# 0007: Linux first, then macOS and Windows

- Status: accepted
- Date: 2026-12-05

## Context

sietch is for a family's computers ([vision](../vision.md)), and those run
Linux, macOS and Windows. It is being built on Linux, and getting one platform
right end to end matters more than covering three early. But some choices made
now are expensive to change later: how paths look in rules, the catalog and
records; where files and settings live; how the daemon runs; and anything
that quietly assumes `/`-separated, case-sensitive paths.

## Decision

1. **Linux first, then macOS and Windows.** Each platform is supported when
   it runs the whole product (daemon, backups, catalog, receiving, UI), not
   before. They come after the Linux product works.
2. **Portable paths everywhere above the OS.** Rules, the catalog, records,
   receives and the protocol use one path form: `/`-separated and absolute,
   with a Windows drive as the first component (`/C/Users/anna/...`, as
   restic shows Windows paths in snapshots). `~` is the person's home folder
   on every platform. Converting to and from native paths happens only in
   shell crates.
3. **Case is a property of the device.** Each device says whether its paths
   are case-insensitive (Windows, macOS by default), and the rule engine
   matches accordingly. Receiving onto such a device reports paths that would
   collide.
4. **Names one platform can't hold** (`:` or `?` on Windows, reserved names
   like `CON`) are reported when receiving or restoring there, not silently
   renamed.
5. **Platform code stays in `sietch-os`**: running as a service (systemd on
   Linux, launchd on macOS, a Windows service), power and metered-network
   state, desktop notifications, the OS keychain, sleep inhibition, and where
   config and data live. Everything else is written once.
6. **The local API has one transport per platform** behind one interface in
   `sietch-os`: a unix socket on Linux and macOS, a named pipe on Windows
   (tokio supports both). The protocol on top is the same.
7. **CI builds and tests on all three** from M2 on: pure crates and the walk
   from the start, the rest as it becomes portable, so Linux-only assumptions
   are caught when they are written.

## Consequences

- `sietch-rules` keeps matching on portable path strings; the walk converts
  native paths. Its `normalize`, `expand_home` and globs need a Windows drive
  case and a case-insensitive mode.
- Hooks are commands, so hook settings need a per-platform form (shell on
  Linux and macOS, PowerShell on Windows).
- File metadata differs (no Unix modes or owners on Windows; extended
  attributes and resource forks): backups store what the platform has, and
  restores onto another platform restore contents and times.
- Packaging differs per platform (a Nix flake and distribution packages, a
  signed macOS app or Homebrew, a Windows installer); that is planned with
  each platform.
