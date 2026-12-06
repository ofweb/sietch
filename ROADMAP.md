# Roadmap

Where sietch is going, in milestones. Each milestone ends with something the
family can use, and says when it's done. Open milestones have their issues on
GitHub, under [milestones](https://github.com/ofweb/sietch/milestones). Why
sietch exists is in [docs/vision.md](docs/vision.md), how it works in
[DESIGN.md](DESIGN.md), and the words are defined in
[The words](DESIGN.md#the-words).

## Direction

- **Every computer is safe without anyone thinking about it:** backups run on
  their own, to disks and off-site, in an open format, and say when something is wrong.
- **One device is enough:** any computer shows every device's files, versions
  and status, even when the others are off. No server.
- **Files go where they are wanted:** a computer receives copies of other
  devices' files by rule or by picking them.
- **Mistakes and ransomware can be undone:** devices can only add; old
  versions are removed only by the administrator.

Computers first, Linux first: macOS and Windows follow, phones later. Local
disks and network shares first; remote providers come as plugins. The CLI
comes first and covers everything; the UI comes on top of the same protocol.

## Now

- **M1: The rule engine.** Rules in TOML (glob, regex, name, size, age, type,
  marker, gitignored, all/any/not), in list order (last match wins), folders
  covering their contents, routing to plans. A parallel walk that skips
  excluded folders. `sietch explain <path>`, `sietch preview [--plan]`, and
  rule tests (`sietch rules test`). Runs without a daemon.
  *Status:* built; being tried on the laptop.
  *Done when:* my real rules preview my home folder in a few seconds and
  explain any path.

## Next

- **M2: First backup, by hand.** `sietch-repo` on `rustic_core`: local
  destinations (a USB disk, a mounted network share; `sietch dest add` /
  `init`, sharing chunker parameters, the password generated into
  1Password), secret references (`op://`, `env://`, `file://`,
  `systemd-creds://`), `sietch run <plan>` backing up exactly what the rules
  select, with live progress, `sietch snapshots`, `sietch restore` to a new
  folder, and cleanup by retention. Every repository the tests write is
  checked and restored with plain `restic`. CI also builds and tests the
  pure crates and the walk on macOS and Windows.
  *Done when:* `sietch run` backs up my laptop to a USB disk and a network
  share, and plain `restic` restores it.
- **M3: The daemon.** `sietch daemon` as a systemd user service with socket
  activation: a core that owns all state, schedules, conditions (AC power,
  metered network), catch-up after sleep, and a queue whose order can be
  changed. `local.db` for jobs and history. Every CLI command goes through the
  daemon.
  *Done when:* plans run on their own for a week, and `sietch queue` shows
  and reorders what's waiting.
- **M4: The catalog.** `shared.db` and records
  ([ADR 0006](docs/adr/0006-shared-state-as-sqlite-records.md)): after each
  run the device publishes what it backed up (runs, file versions, plan
  status) as signed, encrypted records in every destination, with
  checkpoints. `sietch status`, `sietch ls`, `sietch history <path>` read the
  catalog. `sietch sync` rebuilds a device's state from the destinations
  alone.
  *Done when:* I delete sietch's local data, run `sietch sync`, and status and
  file history are back.
- **M5: Several computers.** Joining by invite (destinations, the repository
  password, the administrator's key), device keys and the member list,
  settings as records (`config_file`, newest edit wins), applying other
  devices' records, `sietch devices`, and status for every device. Cleanup
  and check run only on the administrator's computer. Stale devices are
  noticed by the others.
  *Done when:* the laptop and the desktop back up into the same destination
  on a network share, and each shows the other's status and files with the
  other one off.
- **M6: Getting things back.** Browse any device's files and versions,
  compare two versions of a file or folder, `sietch restore --from <device>`
  onto this computer (to a new folder, or in place with confirmation), and
  `sietch dump` for a file or a folder as zip/tar.
  *Done when:* from the laptop I can find any version of any file of the
  desktop and get it back, with the desktop off.
- **M7: Receiving.** Receive rules (`[[receive]]`: from which device, which
  files, into which folder) and one-off copies (`sietch copy <device>:<path>
  <folder>`). Copies are restored from the backups, kept read-only, updated
  when their home device backs up a new version, never overwrite a local
  file, and are left out of this device's own backups.
  *Done when:* the desktop's `Photos` folder appears on the laptop and stays
  current, also while the desktop is off.
- **M8: Safety and notifications.** Mass-change detection (a run where a large
  share of files changed or became unreadable is held and raises an alert),
  alerts as records, the inbox (deduplicated, with actions), stale plans and
  devices, scheduled checks, desktop notifications and healthchecks pings.
  (Local destinations can't protect against ransomware; add-only storage
  comes with storage plugins in M11.)
  *Done when:* encrypting a test folder on the laptop holds its backup and
  alerts the desktop, and a failure on any computer reaches me without
  opening anything.
- **M9: The web UI: status.** The React app embedded in the binary, the event
  socket, generated API types, the Overview (every device and its plans), the
  Devices and Destinations pages, the Queue, the Inbox, and first-run setup.
  Mockups first.
  *Done when:* I'd rather look at the UI than run `sietch status`.
- **M10: The web UI: rules, files and receiving.** The Rules page (list and
  preview side by side, the editor with a WASM preview, explain, tests,
  review before save, config history), browsing every device's files with
  history, comparison, download and restore, and receive rules with "copy to
  this computer".
  *Done when:* my family can find and get back a file, and I can change what
  is backed up and received, without the CLI.
- **M11: Plugins and remote storage.** The WASM plugin host, the SDK, a
  template and a test host; the `storage` world
  ([ADR 0008](docs/adr/0008-storage-providers-as-plugins.md)) and the B2
  plugin with add-only keys per device; 1Password and ntfy become shipped
  plugins.
  *Done when:* the laptop and the desktop back up to B2 through the plugin,
  and their keys can't delete anything.
- **M12: macOS and Windows.** Portable paths and case-insensitive matching
  ([ADR 0007](docs/adr/0007-linux-first-then-macos-and-windows.md)), the
  daemon as a launchd agent and a Windows service, the OS keychains, power
  and network state, notifications, and installers.
  *Done when:* a Mac and a Windows PC join the family setup, back up, and
  receive copies.
- **M13: Items.** Namespaces and items (`sietch item add`), `sietch push
  <item> --label --note --wait`, numbered versions, keep all or the last N,
  and pinning; external tools push and wait for "done". `mc-up` pushes before
  an update.
  *Done when:* `mc-up` makes a new version of a world and waits for it.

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

- **M0: Foundations.** Cargo workspace (`sietch-types`, `sietch-config`,
  `sietch-rules`, `sietch-cli`), `scripts/gate.sh`, GitHub Actions CI,
  `CLAUDE.md`, PR template, `changes/`, and `docs/adr/` with ADRs 0001–0003.
