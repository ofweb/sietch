# 0008: Every destination is a storage plugin

- Status: accepted
- Date: 2026-12-05
- Supersedes: decision 4 of [ADR 0005](0005-storage-through-rustic.md)

## Context

[ADR 0005](0005-storage-through-rustic.md) planned to reach providers through
`rustic_backend`, whose `opendal` services cover B2, S3, Google Drive and
more. Each provider has its own sign-in (B2 keys, Google OAuth), its own way
to make keys add-only, and its own quirks (rate limits, upload caps), and
`opendal` brings about 250 extra crates. Password managers are already
planned as plugins ([DESIGN.md](../../DESIGN.md#plugins-wasm)), with shipped
plugins built like anyone else's.

rustic needs little from a backend: list files with their sizes, read a whole
file or a range, write a file, remove a file, and create the repository.
Without `opendal`, `rustic_core` plus `rustic_backend`'s local backend is
about 240 crates, and works.

## Decision

1. **Every destination is a storage plugin**, local folders included. A
   destination names its plugin and the plugin's settings:

   ```toml
   [destination.usb]
   plugin   = "local"
   path     = "/run/media/me/usb/sietch"
   password = "op://sietch/usb/password"
   ```

   There is one storage interface, and `sietch-repo` only talks to it.
2. **A storage plugin is a WASM component** of a new `storage` world in
   `sietch:plugin@1`, with path-based operations:
   - `list(prefix) -> list<entry>` (name and size)
   - `read(path, range?) -> stream`
   - `write(path, stream)`
   - `remove(path)`, which may refuse when the credentials are add-only
   - `create()`, `info()` (whether the credentials can delete, space used)

   `sietch-repo` defines the same operations as a Rust trait and adapts it to
   rustic's backend trait, mapping restic's layout (`config`, `keys/`,
   `data/xx/`, `index/`, `snapshots/`) and sietch's `sietch/` records to
   paths.
3. **Plugins reach the provider only through the host**: the `http`
   capability for the provider's hosts, and the `secrets` capability for its
   keys, as granted in the config. An interactive sign-in (Google's OAuth) is a
   host capability the plugin asks for, not something it does itself.
4. **B2 is the first storage plugin**, then Google Drive. Both are shipped in
   the binary and built like third-party plugins. An rclone plugin (with the
   `command` capability) can reach anything rclone supports.
5. **`local` is a shipped plugin, native until the plugin host exists**, the
   way 1Password is compiled in until then: it implements the same trait, and
   the config already says `plugin = "local"`. When the host lands, measuring
   throughput decides whether `local` moves into WASM (local disks are much
   faster than networks, so extra copies cost more there). No remote provider
   is compiled in meanwhile.
6. **Add-only is checked**: a plugin reports whether its credentials can
   delete, and sietch warns when a device that isn't the administrator's
   holds keys that can.

## Consequences

- `rustic_backend` is used without default features (local only), or replaced
  by sietch's own `local` implementation of the trait.
- The trait is exercised by every backup, restore and record from M2 on, so
  the plugin interface is proven before the first remote plugin exists.
- The plugin host moves ahead of remote storage on the roadmap; until then,
  computers share destinations through a disk or a network share.
- Pack files (tens of MB) pass through the plugin as streams; throughput is
  measured when the host is built, and the interface stays streaming so large
  files never sit whole in plugin memory.
- Local folders can't be made add-only: a device that can write them can
  delete. They don't protect against ransomware, and sietch accepts that;
  add-only comes with storage plugins and the gateway.
- A provider that needs more than paths (object lock, lifecycle rules) sets
  that up in the plugin's setup step, not in the backend operations.
