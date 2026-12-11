# Roadmap

Where sietch is going, in milestones. Each milestone ends with something the
family can use, and says when it's done. Open milestones have their issues on
GitHub, under [milestones](https://github.com/ofweb/sietch/milestones). Why
sietch exists is in [docs/vision.md](docs/vision.md), how it works in
[DESIGN.md](DESIGN.md), and the words are defined in
[The words](DESIGN.md#the-words).

## Direction

- **Every computer is safe without anyone thinking about it:** backups run on
  their own, to disks and off-site, in an open format, and say when something
  is wrong.
- **One device is enough:** any computer shows every device's files, versions
  and status, even when the others are off. No server.
- **Files go where they are wanted:** a computer receives copies of other
  devices' files by rule or by picking them.
- **Mistakes and ransomware can be undone:** with add-only storage, devices
  can only add; each device removes old versions only from its own backups.

Computers first, Linux first: macOS and Windows follow, phones later. Local
disks and network shares first, then Google Drive; other remote providers
come as storage plugins.
The CLI comes first and covers everything; the UI comes on top of the same
protocol.

## How a milestone is done

**Every "done when" is an automated test** that runs in CI, so progress never
waits for someone to try it by hand. Trying it on real computers is welcome
and finds what tests miss, but no milestone depends on it.

- **End-to-end tests drive the real `sietch` binary** against temporary
  folders: a generated home folder per device, its own config and data
  folders, and a destination folder the devices share. Several devices are
  several of these on one machine.
- **Time is injected**, so schedules, catch-up after sleep and stale devices
  are tested in seconds.
- **Every repository a test writes is checked and restored with plain
  `restic`**, so the format stays open.
- **UI milestones** are tested with Playwright, and their screenshots (each
  state, light and dark, phone width) are attached to the pull request to
  review from anywhere.
- Things that need an account (Google Drive, B2) are tested against a fake server and
  recorded responses; a smoke test against the real service runs when a key
  is configured.

## Next

The milestones after the web UI each bring their own screens, mocked up
first and reviewed as screenshots in the pull request.

- **M12: Plugins, onboarding, and remote storage.** The WASM plugin host, the
  SDK, a template and a test host; the `storage` world (B2 with add-only keys
  per device, `gdrive` moved into a shipped plugin, `local` measured and moved
  if it keeps up) and the `secret-provider` world (1Password as a shipped
  plugin, third-party password managers supported), plus `ntfy`. Native Linux
  OS credential storage (`systemd-creds --user`) for plugin bootstrap tokens
  and optional local secrets, with explicit user control over where backup
  secrets live. Self-onboarding plugins (embedded Markdown setup guides such as
  [docs/google-drive.md](docs/google-drive.md), prerequisite checks, live
  health and reference tests, in-flow sign-in) and full Linux download-to-done
  onboarding across the web UI and CLI (daemon bootstrap with confirmation,
  secret provider and destination setup, recovery summary, and host-captured
  redacted debug logs).
  *Done when:* the M2–M9 end-to-end tests pass with a B2 destination against
  a fake B2 server; a device's add-only key can't delete; plugins only reach
  the hosts and secrets they were granted; Playwright and CLI end-to-end tests
  cover fresh-machine onboarding with a password-manager plugin, Google Drive
  in-flow sign-in, redacted diagnostics on failure, and recovery summary; and
  the real-B2 smoke test passes when a key is configured.
- **M13: macOS and Windows.** Portable paths and case-insensitive matching
  ([ADR 0007](docs/adr/0007-linux-first-then-macos-and-windows.md)), the
  daemon as a launchd agent and a Windows service, the OS keychains, power
  and network state, notifications, and installers.
  *Done when:* the M2–M9 end-to-end tests pass on macOS and Windows in CI,
  including a receive from a Linux device of names Windows can't hold, which
  are reported.
- **M14: Items.** Namespaces and items (`sietch item add`), `sietch push
  <item> --label --note --wait`, numbered versions, keep all or the last N,
  and pinning; external tools push and wait for "done". `mc-up` pushes before
  an update.
  *Done when:* a test script pushes an item with `--wait`, gets success only
  after the version is in every destination, and an unregistered item fails;
  pinned versions survive cleanup.

## Later

- **More providers** as plugins (an rclone plugin reaches the rest).
- **Phones.** Photos and chosen folders uploaded through existing apps to a
  computer, which backs them up as the phone's files; the UI installable on
  the phone; Web Push. Maybe a sietch app.
- **The live link.** Tailscale between computers: live progress of other
  devices, commands to them, and direct copies at home.
- **The home lab.** A Nix flake, a NixOS module and a system service; the
  append-only gateway on an always-on machine.
- **More plugins**: password managers and notification channels.
- **Photo ingest.** iCloud Photos and Google Takeout, as plugins.

## Done

- **M9: Safety and notifications.** A run where at least half the plan's
  files changed, went or became unreadable is held, and cleanup keeps every
  snapshot before it until it's released
  ([ADR 0017](docs/adr/0017-held-runs-and-alerts.md)). Alerts are records
  every device reads, one per problem, counted and resolved; the inbox is
  built from them and shows a held run's changes before releasing it. Each
  device checks its own repositories weekly; new alerts show as desktop
  notifications on every computer; plans ping a healthchecks URL. New:
  `[safety]`, `[notify]`, `ping` on plans, `check` on destinations,
  `sietch runs release`, `sietch dest check`; the Inbox's release and check
  actions and a held chip on the Overview. A test overwrites a folder with
  random bytes on A: the run is held, B's inbox shows it, and cleanup keeps
  the earlier snapshots until it's released; a plan failing three times is
  one inbox item and one notification; a fake healthchecks server gets every
  ping; a scheduled check passes and a damaged repository fails one.
  Playwright releases a held run from the Inbox.

- **M8: Receiving.** `[[receive]]` rules keep copies of another device's
  files here, from its backups, so it can be off; `sietch copy` takes a file
  or folder once ([ADR 0016](docs/adr/0016-receiving.md)). Copies are
  read-only, follow the other device's backups, never overwrite a file they
  didn't put there (a file in the way or a copy changed here is left alone
  and shows in the inbox), and are left out of this device's backups. New:
  `sietch receive ls|add|rm|run`, `sietch copy`; Files → "Copy to this
  computer…" and "Received here" on Devices. A test receives B's pictures on
  A with B stopped, follows B's changes, deletions and new files, reports a
  file in the way and a changed copy, checks A's backups skip the copies,
  and stops the receive; Playwright copies a file and sets up and stops a
  receive.

- **M11: The web UI: rules.** The Rules page: the rules in order with
  move, turn off, duplicate and delete; an editor with a matcher builder,
  validation and a "matches here" sample; the preview tree with the rule that
  decided each folder; explain; the rule tests; review before save with the
  change per plan and the config diff; and config history with undo
  ([ADR 0015](docs/adr/0015-rules-in-the-browser.md)). The rule engine runs
  in the page as WebAssembly. A save that would make a rule test fail is
  refused. New: `sietch config history`, `sietch config revert`,
  `config set -m`. Playwright edits a rule and sees the preview change, is
  stopped by a failing test, and undoes a save.

- **M7: Getting things back.** Every device's files can be browsed as any
  run had them, with or without that device on
  ([ADR 0014](docs/adr/0014-getting-things-back.md)). Two runs compare to
  the files added, removed and changed; `sietch dump` and the UI's download
  stream a file, or a folder as zip or tar; `restore --in-place` puts files
  back where they were, after confirmation. The web UI's Files page has
  browsing, versions, comparison, download and restore. New: `sietch runs`,
  `sietch compare`, `sietch dump`, `ls --run`, `restore --in-place`. An end
  to end test restores every version of another device's file with that
  device stopped; Playwright finds and restores an older version.

- **M10: The web UI: status.** `sietch ui` opens the web UI, served by the
  daemon on `127.0.0.1` and signed in with a one-time link
  ([ADR 0013](docs/adr/0013-web-ui-api-and-sign-in.md)). It has the
  Overview (every device and its plans, Back up now), the Queue (live
  progress, move, cancel, retry, pause), the Inbox (failed and overdue plans,
  stale devices, config problems), Devices (invite, join, remove),
  Destinations (folders and Google Drive) and first-run setup, in light and
  dark and at phone width. The API types are generated from the protocol.
  New: `sietch ui`, `sietch inbox`, `sietch plans add`. Playwright drives
  every page and state against the real binary with three computers.

- **M6: Google Drive.** A `gdrive` destination: a folder in My Drive reached
  through sietch's own Drive v3 client
  ([ADR 0012](docs/adr/0012-google-drive.md)). The user brings an OAuth
  client limited to `drive.file`, so sietch sees only the files it created;
  `sietch dest sign-in` signs in through the browser and prints a refresh
  token for the user's secret store, and the config keeps only its
  reference. Packs are 128 MiB; uploads are resumable and retried with
  backoff, and a run stopped by Drive's 750 GB daily limit says so and picks
  up on a later run; deleted files go to Drive's trash. New:
  `sietch dest add --plugin gdrive`, `sietch dest sign-in`,
  [docs/google-drive.md](docs/google-drive.md).
  An end-to-end test runs against a fake Drive server:
  - a destination that isn't signed in says so, and sign-in yields a token;
  - a laptop backs up, a desk pairs with it, restores the laptop's files
    and lists them;
  - cleanup moves files to the trash;
  - a run stopped by the daily upload limit fails with that reason and the
    next run finishes it, restoring identical files;
  - plain `restic check` passes on a copy of the repository.
  A smoke test round-trips through real Drive when a token is configured.

- **M5: Several computers.** Each device has its own repository in each
  destination, which only it writes, with a password derived from its device
  key (`sietch dest password` shows it). `sietch invite` writes an invite file
  with the destinations (secret references, never passwords), the inviting
  device's keys and a one-time secret; `sietch join` names the device, adds
  the destinations and publishes a join proof, which the inviting device
  checks before listing it as a peer. Paired devices give each other read
  keys, sealed to each one's encryption key, and trust the devices their
  peers list ([ADR 0011](docs/adr/0011-devices-and-read-keys.md)). Settings
  are published read-only. Devices and plans that stop show as stale.
  `sietch devices rm` on any device removes a lost one: its read keys are
  deleted and its later records don't count. New: `sietch devices [rm]`,
  `sietch config show|set`, `sietch dest password`, `--device` on `status`,
  `rules`, `config show`, `snapshots` and `restore`.
  An end-to-end test pairs a laptop and a desk through one shared folder:
  - an unpaired device with its own repository there is ignored and gets no
    key;
  - each shows the other's status, files and settings with the other's
    daemon stopped, and can't change its settings;
  - the laptop restores the desk's files from the desk's repository;
  - the stopped desk shows as stale three days on;
  - removing the desk deletes its read key, and its later records are
    ignored;
  - each repository passes `restic check` with its owner's password.

- **M4: The catalog.** After each run the worker lists the new snapshot and
  records the run and every file version it opened or closed in `shared.db`;
  plan status lives there too. Each change is a signed, encrypted record that
  the daemon publishes to every destination, with a checkpoint every 20
  records, and reads back from them
  ([ADR 0006](docs/adr/0006-shared-state-as-sqlite-records.md),
  [ADR 0010](docs/adr/0010-records-keys-and-sync.md)). A device is named by
  `[device] id` or its hostname, and signs with a key kept beside its config.
  New: `sietch sync`, `sietch ls`, `sietch history <path>`. An end-to-end
  test makes thirteen runs with changes in between, deletes the device's data,
  syncs, and gets the same `status`, `ls` and `history`; a second device
  reads the first one's catalog and refuses a tampered record and one out of
  order; every repository passes `restic check`.
- **M3: The daemon.** `sietch daemon` owns the queue and each plan's
  history in `local.db`, and runs as a socket-activated systemd user service
  (`sietch daemon install`). Schedules (intervals, times of day and week,
  `manual`) with catch-up after sleep and backoff after failures; conditions
  (AC power, metered network) from `sietch-os`; a queue with priorities,
  positions, pause, cancel and retry. Every command but the rule tools goes
  through the daemon, and jobs run in worker processes
  ([ADR 0009](docs/adr/0009-the-daemon-and-its-workers.md)). New:
  `sietch status`, `sietch queue ls|move|prio|cancel|retry|pause|resume|wait`,
  `sietch dest add|rm`, and `--wait` on `run`, `cleanup` and `restore`. An
  end-to-end test runs the real binaries on an injected clock: plans run on
  schedule, catch up once after a three-day jump, wait for AC power, run in
  the order the paused queue was given, and a daemon killed mid-backup
  resumes on restart; every repository passes `restic check`.
- **M2: First backup, by hand.** `sietch-repo` on `rustic_core`, with the
  storage trait and the native `local` plugin
  ([ADR 0008](docs/adr/0008-storage-providers-as-plugins.md)); secret
  references (`env://`, `file://`, `op://`, `systemd-creds://`) resolved in
  memory; `sietch dest ls|init` (chunker parameters shared by every
  destination); `sietch run <plan>` backing up exactly what the rules select,
  with live progress and unchanged files not read again; `sietch snapshots`;
  `sietch restore` to a new folder; `sietch cleanup` by retention with
  rustic's two-phase prune. An end-to-end test backs up a generated home
  folder with two plans to two destinations and restores each, through
  sietch and through plain restic, byte for byte. CI runs it on Linux with
  restic installed, and tests the portable crates on macOS and Windows.
- **M1: The rule engine.** Rules in TOML (glob, regex, name, size, age, type,
  marker, gitignored, all/any/not), in list order (last match wins), folders
  covering their contents, routing to plans. A parallel walk that skips
  excluded folders. `sietch explain <path>`, `sietch preview [--plan]`, and
  rule tests (`sietch rules test`), with every example in
  [docs/rules.md](docs/rules.md) run as a test. A generated 145,000-file tree
  previews in about 0.1 s.
- **M0: Foundations.** Cargo workspace (`sietch-types`, `sietch-config`,
  `sietch-rules`, `sietch-cli`), `scripts/gate.sh`, GitHub Actions CI,
  `CLAUDE.md`, PR template, `changes/`, and `docs/adr/` with ADRs 0001–0003.
