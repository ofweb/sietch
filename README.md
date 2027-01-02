# sietch

Backups for a household's computers, on [restic](https://restic.net)'s
format. Each computer backs up what its rules pick, on a schedule, to a disk,
a NAS or Google Drive. Every computer can see every other computer's files,
history and health, and can get them back. It does all this from one binary,
`sietch`, with a CLI and a web UI.

It's young: Linux only for now (macOS and Windows come in M13), and the
config format can still change. [.workflow/backlog.md](.workflow/backlog.md)
says what's planned, and [.workflow/direction.md](.workflow/direction.md) says
where sietch is heading.

## What you need

- **Rust**: [rustup](https://rustup.rs) installs the version in
  `rust-toolchain.toml` by itself.
- **Rune** uses the toolchain pinned in `ui/rust-toolchain.toml`. Run
  `(cd ui && rustup show && cargo install wasm-bindgen-cli --version 0.2.126 --locked)`
  before building the web UI.
- **Node 22 and pnpm** for the web UI: `corepack enable` gives you pnpm.
  Without them, `sietch` still builds, with a page that says the UI wasn't
  built.
- **[just](https://github.com/casey/just)** to run the recipes below:
  `cargo install just`, or your package manager's `just`.

Run `just` on its own to list the recipes.

The browser and Linux desktop share the Rust views in `ui/src`. The browser
loads Rune as WebAssembly. A small JavaScript adapter handles HTTP, live
updates, history and downloads. The desktop connects to the daemon socket.
Run `just test-ui` for headless interaction tests. Restart `just dev` after
editing Rust to rebuild the browser module.

## Try it without touching your setup

`just try` builds everything and starts a daemon in `.sandbox/`, with its own
config, catalog and socket. Your `~/.config/sietch` is never touched. The
sandbox reads your real files when you back them up, but it only writes
backups to destinations you add.

```bash
just try
```

Leave it running. In a second terminal, sign in to its web UI. On the
Overview, **Set up backups** walks you through adding a destination and a
plan:

```bash
just ui
```

Or set it up from the CLI. `just sietch …` runs any `sietch` command against
the sandbox. `.sandbox/backups` is there for backups to go in:

```bash
just sietch dest add backups --path "$PWD/.sandbox/backups"
```

```bash
just sietch dest init backups
```

```bash
just sietch plans add documents --dest backups --folder ~/Documents
```

```bash
just sietch run documents --wait
```

```bash
just sietch status
```

`just reset` deletes the sandbox, its backups included.

## Install it for real

`just install` does three things:
- builds an optimized `sietch`;
- copies it to `~/.local/bin`;
- runs `sietch daemon install`, which writes systemd user units, installs a desktop menu entry and icon, reloads systemd, and enables and starts the daemon (pass `--no-start` to only write files; `loginctl enable-linger` is left at your system default).

```bash
just install
```

Then add where backups go and what to back up. The config this writes is
`~/.config/sietch/sietch.toml`. Edit it by hand too: sietch keeps your
comments and layout.

```bash
sietch dest add usb --path /media/usb/sietch
```

```bash
sietch dest init usb
```

```bash
sietch plans add documents --dest usb --folder ~/Documents --schedule daily
```

```bash
sietch ui
```

The config example in [docs/config.md](docs/config.md) shows what a config
can hold: destinations, plans, retention, safety, notifications and pings. For
rules, see [docs/rules.md](docs/rules.md); for Google Drive, see
[docs/google-drive.md](docs/google-drive.md); for NixOS and headless servers,
see [docs/nixos.md](docs/nixos.md).

### A second computer

On the first computer, invite it. This writes an invite file to take to the
other computer:

```bash
sietch invite desk
```

On the second computer, after installing sietch there:

```bash
sietch join sietch-invite-desk.toml
```

### Everyday commands

| | |
|---|---|
| `sietch status` | each plan: its last run, its next, and what it waits for |
| `sietch inbox` | what needs looking at, on every computer |
| `sietch run <plan> --wait` | back up now |
| `sietch ls <folder>` and `sietch history <file>` | what's backed up, and every version of it |
| `sietch restore latest <path> --plan <plan> --to <folder>` | get files back |
| `sietch explain <path>` and `sietch preview` | which rules pick what |
| `sietch ui` | the web UI, signed in (opens `/setup` on a new computer) |
| `sietch doctor` | check system health and print redacted diagnostics (`--json`, `--markdown`) |
| `sietch daemon logs` | show recent daemon logs (`start`, `stop`, `restart`, `status`, `install` also available) |

Every command has `--help`.

## Working on it

| Recipe | What it does |
|---|---|
| `just build` | builds the web UI, then the debug `sietch` that embeds it |
| `just dev` | builds Rune and starts the web UI on <http://localhost:5173>, talking to the sandbox daemon (run `just try` first). It prints a sign-in link |
| `just test` | Rust tests: unit tests and the end-to-end tests that run real daemons |
| `just test-ui` | tests Rune navigation, forms and daemon requests without a display |
| `just snapshot-ui` | renders sample plans to `ui/target/overview.png` without contacting the daemon |
| `just desktop` | opens the same Rune interface as `sietch ui` in a Linux window using the local daemon socket |
| `just test-web` | the web UI's Playwright tests, in light, dark and at phone width |
| `just fmt` and `just lint` | rustfmt, and clippy as CI runs it |
| `just gate` | every check CI runs. Run it before a pull request; `just gate --quick` skips the wasm build and the web UI |

The tests never touch your setup: each one makes its own computers in a
temporary folder.

Before changing anything, read [CLAUDE.md](CLAUDE.md), which covers the
crate layout, pitfalls and the working agreement. Then read
[.workflow/direction.md](.workflow/direction.md) and
[.workflow/context.md](.workflow/context.md) for the direction and vocabulary,
and `.workflow/decisions/` for product and architecture decisions.

## Licence

Copyright (C) 2026 Sune Scheuerlein-Tougaard

sietch is free software under the [GNU Affero General Public License](LICENSE),
version 3 or any later version. If you change it and let others use your
changed version, including over a network through its web UI, you must offer
them its source under the same licence.
