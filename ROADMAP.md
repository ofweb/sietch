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
  can only add; old versions are removed only by the administrator.

Computers first, Linux first: macOS and Windows follow, phones later. Local
disks and network shares first; remote providers come as storage plugins.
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
- Things that need an account (B2) are tested against a fake server and
  recorded responses; a smoke test against the real service runs when a key
  is configured.

## Next

- **M6: Getting things back.** Browse any device's files and versions,
  compare two versions of a file or folder, `sietch restore --from <device>`
  onto this computer (to a new folder, or in place with confirmation), and
  `sietch dump` for a file or a folder as zip/tar.
  *Done when:* a test restores every version of a file of device B onto
  device A, with B's daemon stopped, and each matches what B had at that run;
  a folder comparison lists exactly the files added, removed and changed; and
  `dump` produces a zip with the right contents.
- **M7: Receiving.** Receive rules (`[[receive]]`: from which device, which
  files, into which folder) and one-off copies (`sietch copy <device>:<path>
  <folder>`). Copies are restored from the backups, kept read-only, updated
  when their home device backs up a new version, never overwrite a local
  file, and are left out of this device's own backups.
  *Done when:* a test receives B's `Photos` on A; after B changes, adds and
  deletes photos and backs up, A's copies follow; a local file in the way is
  left alone and reported; A's own backups don't contain the copies; and all
  of it works with B stopped.
- **M8: Safety and notifications.** Mass-change detection (a run where a large
  share of files changed or became unreadable is held and raises an alert),
  alerts as records, the inbox (deduplicated, with actions), scheduled checks
  (on the administrator), desktop notifications and healthchecks pings.
  (Local destinations can't protect against ransomware; add-only storage
  comes with storage plugins in M11.)
  *Done when:* a test overwrites a folder with random bytes on A: the run is
  held, B's inbox shows the alert, and cleanup keeps every snapshot before the
  held run until it is released; a failing plan raises one inbox item, not
  one per run; and a fake healthchecks server receives the pings.
- **M9: The web UI: status.** The React app embedded in the binary, the event
  socket, generated API types, the Overview (every device and its plans), the
  Devices and Destinations pages, the Queue, the Inbox, and first-run setup.
  Mockups first, as screenshots in the pull request.
  *Done when:* Playwright tests drive each page against a test daemon with
  two simulated devices, covering empty, loading, error and populated states
  in light and dark and at phone width, and the screenshots are reviewed.
- **M10: The web UI: rules, files and receiving.** The Rules page (list and
  preview side by side, the editor with a WASM preview, explain, tests,
  review before save, config history), browsing every device's files with
  history, comparison, download and restore, and receive rules with "copy to
  this computer".
  *Done when:* Playwright tests edit a rule and see the preview change, find
  a file of another device and restore an older version of it, and set up a
  receive, with screenshots reviewed as in M9.
- **M11: Plugins and remote storage.** The WASM plugin host, the SDK, a
  template and a test host; the `storage` world and the B2 plugin with
  add-only keys per device; 1Password and ntfy become shipped plugins;
  `local` is measured as WASM and moved if it keeps up.
  *Done when:* the M2–M8 end-to-end tests pass with a B2 destination against
  a fake B2 server; a device's add-only key can't delete; plugins only reach
  the hosts and secrets they were granted; and the real-B2 smoke test passes
  when a key is configured.
- **M12: macOS and Windows.** Portable paths and case-insensitive matching
  ([ADR 0007](docs/adr/0007-linux-first-then-macos-and-windows.md)), the
  daemon as a launchd agent and a Windows service, the OS keychains, power
  and network state, notifications, and installers.
  *Done when:* the M2–M8 end-to-end tests pass on macOS and Windows in CI,
  including a receive from a Linux device of names Windows can't hold, which
  are reported.
- **M13: Items.** Namespaces and items (`sietch item add`), `sietch push
  <item> --label --note --wait`, numbered versions, keep all or the last N,
  and pinning; external tools push and wait for "done". `mc-up` pushes before
  an update.
  *Done when:* a test script pushes an item with `--wait`, gets success only
  after the version is in every destination, and an unregistered item fails;
  pinned versions survive cleanup.

## Later

- **Google Drive**, as a storage plugin with an OAuth sign-in; more providers
  as plugins (an rclone plugin reaches the rest).
- **Phones.** Photos and chosen folders uploaded through existing apps to a
  computer, which backs them up as the phone's files; the UI installable on
  the phone; Web Push. Maybe a sietch app.
- **The live link.** Tailscale between computers: live progress of other
  devices, commands to them, and direct copies at home.
- **The home lab.** A Nix flake, a NixOS module and a system service; the
  append-only gateway and the administrator's cleanup on an always-on
  machine.
- **More plugins**: password managers and notification channels.
- **Photo ingest.** iCloud Photos and Google Takeout, as plugins.

## Done

- **M5: Several computers.** The first device to `sietch invite` another
  becomes the administrator. An invite file carries the destinations (secret
  references, never passwords), the administrator's key and a one-time secret.
  `sietch join` names the device, adds the destinations and publishes a join
  proof, which the administrator checks before adding the device to the member
  list. Only that list says whose records count, with which key
  ([ADR 0011](docs/adr/0011-joining-members-and-settings.md)). Settings are
  records: each device publishes its config files, and each file's newest
  edit, by the device or the administrator, holds on both. Devices and plans
  that stop show as stale. Cleanup works per device, and only on the
  administrator once there is one. New: `sietch devices [rm]`,
  `sietch config show|set`, `--device` on `status`, `rules` and `cleanup`.
  An end-to-end test joins a laptop and a desk through one shared folder:
  - each shows the other's status and files with the other's daemon stopped;
  - a rule the laptop disables for the desk applies there;
  - two edits of one file end the same on both;
  - an uninvited device and a removed one's later records are ignored;
  - the stopped desk shows as stale three days on;
  - the repository passes `restic check`.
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
