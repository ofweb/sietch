# Roadmap

Where sietch is going, in milestones. Each milestone ends with something I
can use on my laptop, and says when it's done. Open milestones have their
issues on GitHub, under
[milestones](https://github.com/ofweb/sietch/milestones). The design behind it is in
[DESIGN.md](DESIGN.md); the words are defined in
[The words](DESIGN.md#the-words).

## Direction

- **Backups I don't think about:** plans run on their own, from anywhere, and
  tell me when something is wrong.
- **Versions I choose:** a script or I can push a named version of an item at
  any time.
- **Getting things back is easy:** find a file, see its versions, download
  it or restore it.
- **Rules I can see:** what is backed up, and where, is visible and explained.

The CLI comes first and covers everything; the UI comes on top of the same
protocol.

## Now

- **M0: Foundations.** The Cargo workspace with its first crates
  (`sietch-types`, `sietch-config`, `sietch-rules`, `sietch-cli`), the gate
  script, CI on every pull request, conventions (`CLAUDE.md`), a changelog
  folder, and `docs/adr/` with a template.
  *Done when:* `scripts/gate.sh` passes in CI on an empty `sietch --help`.
- **M1: The rule engine.** Rules in TOML (glob, regex, name, size, age, type,
  marker, all/any/not), names and priorities (highest wins, ties exclude),
  excluded folders aren't looked into unless a higher rule could re-include,
  routing to plans. A parallel walk of the files. `sietch explain
  <path>`, `sietch preview [--plan]`, and rule tests (`sietch rules test`).
  Runs without a daemon.
  *Done when:* my real rules preview my home folder in a few seconds and
  explain any path.

## Next

- **M2: First backup, by hand.** Destinations (Google Drive and B2 through
  rclone) and `sietch dest add` / `init`, which creates the repository and
  saves its password in 1Password. Secret references (`op://`, `env://`,
  `file://`, `systemd-creds://`). `sietch run <plan>` compiles the rules into
  a restic backup, with live progress. Cleanup by retention. `sietch
  snapshots`.
  *Done when:* `sietch run drive-hourly` and `sietch run b2-nightly` back up
  my laptop and I can list the snapshots.
- **M3: The daemon and the queue.** `sietch daemon` as a systemd user service
  with socket activation. A core that owns all state, schedules, conditions
  (AC power, metered network), catch-up after sleep, and a queue with
  priorities (from the plan, changeable per job) and positions that can be
  changed. A store for jobs and
  history. Every CLI command goes through the daemon.
  *Done when:* plans run on their own for a week, and `sietch queue` shows
  and reorders what's waiting.
- **M4: Items.** Namespaces and items (`sietch item add`), `sietch push
  <item> --label --note --wait`, numbered versions, keep all or the last N,
  and pinning. `mc-up` pushes before an update.
  *Done when:* `mc-up` makes a new version of a world and waits for it.
- **M5: Getting things back.** The file index (from `restic diff`), `sietch
  history <path>`, `sietch restore` to a new folder or in place, and `sietch
  dump` for a file or a folder as zip/tar.
  *Done when:* I can find any file's versions and get one back, by CLI.
- **M6: The inbox and notifications.** Inbox items (deduplicated, with
  actions), stale plans, secrets that can't be read, desktop notifications,
  and healthchecks pings.
  *Done when:* a failure on the laptop reaches me without opening anything.
- **M7: The web UI: status.** The React app embedded in the binary, the
  event socket, generated API types, the Overview with plan cards, the Queue
  with positions, the Inbox, and first-run setup. Mockups first.
  *Done when:* I'd rather look at the UI than run `sietch status`.
- **M8: The web UI: rules, items and restore.** The Rules page (list and
  preview side by side, the editor with a WASM preview, explain, tests,
  review before save, config history), the Items pages, and Snapshots with
  file history, download and restore.
  *Done when:* I can change what's backed up, and get a file back, without
  the CLI.
- **M9: The phone.** The UI over Tailscale (`tailscale serve` and an identity
  check), installable as a web app, with Web Push.
  *Done when:* a failed backup pushes to my phone and I can retry from it.

## Later

- **M10: Plugins.** The WASM plugin host, the SDK, a template and a test
  host. 1Password and ntfy become shipped plugins; more password managers
  and notification channels as plugins.
- **M11: The home lab.** A Nix flake, a NixOS module and a system service,
  for when the home lab is back on NixOS.
- **Several machines.** Deferred until it has had more thought; see
  [DESIGN.md](DESIGN.md#several-machines-deferred-needs-more-thought).
- **Mirrors and the gateway.** Mirror destinations, `restic copy`, and an
  append-only gateway on the home lab.
- **Photo ingest.** iCloud Photos and Google Takeout, as plugins, for two
  people.

## Done

Nothing yet.
