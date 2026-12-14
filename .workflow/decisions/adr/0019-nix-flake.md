# ADR-0019: A Nix flake in the repository

Status: Accepted

## Context

Some households run NixOS or home-manager, where `sietch daemon install`
writing units into `~/.config/systemd/user` fights the declarative setup, and
the always-on home server of B-0008 is likely to be a NixOS machine. sietch
also builds from more than Cargo: the web UI with pnpm, and the rule engine
and shipped plugins for `wasm32-unknown-unknown` from build scripts.

## Decision

1. **The flake lives in the repository** (`flake.nix`, `nix/`), so it changes
   with the code it builds, rather than in nixpkgs first.
2. **One toolchain:** the package and dev shell use `rust-toolchain.toml`
   through rust-overlay, so Nix builds what rustup builds.
3. **The binary is built like `just release`:** the web UI is built from a
   fixed-output pnpm store (`fetchPnpmDeps`) before cargo runs, and the
   plugin workspace's lock file is vendored beside the main one, so the
   build scripts never reach the network.
4. **The daemon stays a per-user systemd unit:** the package ships the same
   `sietch.socket` and `sietch.service` as `sietch daemon install`; the
   NixOS module enables them for every user, the home-manager module for
   one. No system-wide service until the gateway needs one.
5. **sietch finds units where systemd does:** `sietch ui` and `sietch doctor`
   look through systemd's user unit search path, and desktop files through
   `XDG_DATA_DIRS`, instead of only the folders `sietch daemon install`
   writes to.

## Consequences

- A change to `web/pnpm-lock.yaml` changes the pnpm store's hash in
  `nix/package.nix`; the `nix` CI job fails until it's updated.
- The package doesn't run the tests: they need restic, a systemd user
  session and a browser. `nix flake check` runs a NixOS VM test of the module
  instead, and the gate runs from `nix develop`.

## Related records

- [B-0008: Home lab packaging and append-only gateway](../../backlog.md#b-0008-home-lab-packaging-and-append-only-gateway)
- [ADR-0007: Linux first, then macOS and Windows](0007-linux-first-then-macos-and-windows.md)
- [ADR-0009: The daemon and its workers](0009-the-daemon-and-its-workers.md)
