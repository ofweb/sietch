# CLAUDE.md

Guidance for people and agents working on **sietch**. Read
[.workflow/direction.md](.workflow/direction.md) for the intended end state,
[.workflow/context.md](.workflow/context.md) for agreed terms,
[.workflow/backlog.md](.workflow/backlog.md) and `.workflow/features/` for
future work and Feature Briefs, and `.workflow/decisions/` for PDRs and ADRs.

## Architecture map

sietch is a single binary (`sietch`) built from a Cargo workspace with three
layers of crates ([ADR-0001](.workflow/decisions/adr/0001-one-binary-and-crate-layout.md)):

| Layer | Crates | Rules |
|---|---|---|
| **Pure** | `sietch-types`, `sietch-config`, `sietch-rules`, `sietch-sched`, `sietch-proto`, `sietch-catalog`, `sietch-wasm` (the rule engine for the browser; later `sietch-plugin`) | Zero I/O, no OS/process/clock/filesystem dependencies. Must build for `wasm32-unknown-unknown` (`scripts/gate.sh` enforces this). Unit-tested directly without mocks. |
| **Shell** | `sietch-walk`, `sietch-repo`, `sietch-secrets`, `sietch-store`, `sietch-os` (later `sietch-plugin-host`) | Thin imperative shell performing I/O around pure crates. Platform-specific code lives only in `sietch-os`. |
| **Wiring** | `sietch-daemon`, `sietch-cli` (later `sietch-web`) | Composes pure + shell crates into the CLI, daemon, HTTP/WebSocket API, and embedded web UI. |

## Where state lives

- **Config (source of truth):** `~/.config/sietch/sietch.toml` and `conf.d/*.toml`
  (`--config <dir>` or `SIETCH_CONFIG_DIR` to point elsewhere),
  with config history for undo in `.history/` beside them. All programmatic edits
  go through `toml_edit` so hand-written comments and formatting survive.
- **Runtime state:** SQLite under `$XDG_DATA_HOME/sietch/` (overridable via
  `SIETCH_HOME` for tests): `shared.db`, this device's copy of every device's
  catalog, status and settings, kept in sync through records in the storage
  ([docs/shared-state.md](docs/shared-state.md)), and `local.db` for jobs,
  queue and caches. Both can be rebuilt; nothing lives only there.
- **IPC socket:** Unix domain socket under `$XDG_RUNTIME_DIR/sietch/` (systemd
  socket-activated).
- **Secrets:** Plaintext secrets are never written to disk by sietch. Config
  stores only secret references (`op://...`, `keychain://...`, `env://...`,
  `file://...`, `systemd-creds://...`), resolved at job time and held in
  memory with `secrecy` ([ADR-0018](.workflow/decisions/adr/0018-secrecy-for-all-secrets.md)).
  Two host-local files live on disk (mode 0600) and cannot be rebuilt from
  storage: `device.key` in the config folder (signs records only;
  [ADR-0010](.workflow/decisions/adr/0010-records-keys-and-sync.md)), and
  host-bound `systemd-creds --user` ciphertext files (`keychain://<name>`)
  under `$XDG_DATA_HOME/sietch/credentials/` (used for machine-local provider
  bootstrap tokens and optional local secrets; see PDR-0002).

## Pitfalls

- **Keep pure crates pure.** Never pull `tokio`, `std::fs`, `std::process`, or
  OS-specific crates into pure crates; they compile to `wasm32-unknown-unknown`
  so `sietch-rules` can run directly in the browser.
- **Linux first, not Linux only.** macOS and Windows follow
  ([ADR-0007](.workflow/decisions/adr/0007-linux-first-then-macos-and-windows.md)): paths
  above the OS are portable (`/`-separated, `/C/...` for Windows drives),
  and anything platform-specific goes in `sietch-os`.
- **Keep restic's vocabulary internal.** User-facing UI, CLI, and docs use
  [.workflow/context.md](.workflow/context.md): *cleanup*, *check*, *label*, *destination*
  (not `forget`, `prune`, `tag`, `repository`).
- **No dragging anywhere in the UI.** Order in both the Queue and Rules is
  changed with move up/down arrows and a position menu.
- **One protocol, full CLI parity.** Every API request in `sietch-proto` has a
  CLI command (enforced by tests) and TypeScript types are generated, never
  hand-copied.
- **Keep docs current.** Keep `.workflow/` current when direction, backlog,
  feature behaviour, terms, or decisions change (PDRs in
  `.workflow/decisions/pdr/`, ADRs in `.workflow/decisions/adr/`). When rules
  change, update [docs/rules.md](docs/rules.md): its TOML examples and their
  `[[test]]` blocks run as a test.

## Working agreement

- **Issues & milestones:** Track work in GitHub milestones and issues. Reference
  the issue in commits and pull requests (`Closes #<n>`).
- **Conventional Commits:** Use `feat:`, `fix:`, `docs:`, `refactor:`, `test:`,
  `chore:`, `ci:` prefixes with concise, imperative subjects.
- **Push after every commit:** Keep the remote branch up to date after every
  commit.
- **Pull requests:** Use `.github/PULL_REQUEST_TEMPLATE.md`. Run
  `./scripts/gate.sh` locally before opening or updating a PR (use
  `./scripts/gate.sh --quick` while iterating).
- **Changelog:** Add one file in `changes/` per user-visible change:
  `<issue>-<slug>.<added|changed|fixed|removed>.md` (see
  [changes/README.md](changes/README.md)).
- **UI work starts with mockups:** Before implementing a screen or flow, mock
  its empty, loading, error, and populated states in light and dark themes and
  at phone width.

## Rust style rules

- **Functional core, imperative shell:** Put logic, validation, scheduling, and
  state transitions in pure crates; keep shell crates small and side-effect
  focused.
- **Storage through rustic:** all `rustic_core` use stays in one shell crate
  (`sietch-repo`); repositories must stay readable by plain `restic`
  ([ADR-0005](.workflow/decisions/adr/0005-storage-through-rustic.md)).
- **Newtypes over primitives:** Use `sietch-types` (`PlanId`, `DestinationId`,
  `ItemId`, `SecretRef`, `ByteSize`, ...) instead of raw `String` or `u64`.
- **Secrets via `secrecy`:** Wrap all in-memory secrets in `secrecy`
  (`SecretString`, `SecretBox<T>`) and call `.expose_secret()` only at the
  final sink ([ADR-0018](.workflow/decisions/adr/0018-secrecy-for-all-secrets.md)).
- **Errors:** `thiserror` for structured error enums in library crates; `er` in
  binaries for contextual error propagation.
- **No `unsafe`:** `unsafe_code = "deny"` is enforced across the workspace.
- **Lints:** Prefer `#[expect(lint, reason = "...")]` over `#[allow(...)]`.
  Never silence clippy warnings without a concrete reason.
- **Comments explain *why*, not *what*:** Let clear types and names explain what
  the code does; reserve comments for invariants, trade-offs, and non-obvious
  constraints.
