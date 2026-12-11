# sietch — design

> Status: draft. The rule engine (M1) is done; the rest isn't built yet. This
> document is updated as decisions are made; see [Decision log](#decision-log).

sietch keeps a family's computers backed up off-site and lets any of them see,
and get back, every device's files and versions. Each computer runs sietch: it
backs up what its rules select, in restic's format through
[rustic](https://github.com/rustic-rs/rustic), to local disks and network
shares (and, through storage plugins, to providers such as Backblaze B2), and
publishes what it backed up as encrypted records next to the backups. Every computer reads every other computer's records, so any one
of them shows the whole family without a server. Linux first, then macOS and
Windows.

Why, and what's in and out of scope: [docs/vision.md](docs/vision.md). The
order things get built in: [ROADMAP.md](ROADMAP.md).

## The words

These are the terms the UI, the CLI, the docs and the code all use. When a
term changes, it changes here first.

Files reach a destination in two ways: **plans** back up whatever the
**rules** pick, on a schedule; **items** are registered things you **push**
new **versions** of, when you decide. Other computers get copies through
**receives**.

| Term | Meaning | Example |
|---|---|---|
| **Device** | A computer running sietch (later also a phone). Belongs to a person. | the laptop |
| **Person** | Someone in the family whose devices sietch looks after. | Anna |
| **Administrator** | The person who sets sietch up, and whose device alone may clean up. | |
| **Setup** | The devices, people and destinations that share one sietch: everyone in it can see all of its files. | the family |
| **Destination** | Where backups are stored. Holds one encrypted restic repository shared by all devices of the setup. | a USB disk, a NAS share, Backblaze B2 (plugin) |
| **Snapshot** | One saved state of some files in a destination. Every restore and download comes from a snapshot. A plan run makes one; a push makes one, and that snapshot *is* the version. | `3e7a55d0` |
| **Rule** | Matches files (glob, regex, size, age, marker file, ...) and includes or excludes them. For included files it says which plans they go to. Rules are in order; the last match wins. | `#6` (`build output`): exclude `re:/(node_modules\|target)/` |
| **Plan** | A recurring backup of one device to one destination: how often (schedule), how long snapshots are kept (retention), and when to wait (conditions). Each run of a plan makes a snapshot. | `b2-hourly`, `usb-daily` |
| **Run** | One backup of a plan, and what it found: files new, changed and removed. | |
| **Catalog** | Every device's backed-up files and their versions, readable on every device. | |
| **Record** | A file a device publishes next to the backups with its latest changes to the catalog, its status or the settings. | |
| **Receive** | A computer getting copies of another device's files, by a receive rule or picked once. | the desktop's `Photos` on the laptop |
| **Copy** | A received file: read-only, updated when its home device backs up a new version. | |
| **Namespace** | A group of items, with defaults for them: hooks, destinations, how many versions to keep. | `minecraft` |
| **Item** | A thing you registered and push versions of: one or more paths, optionally with globs to leave out. Belongs to a namespace. | `minecraft/adventure` |
| **Version** | One push of an item. Numbered (v1, v2, ...) by sietch, with an optional label and note. | `minecraft/adventure` v4 "pre-update" |
| **Push** | Saving a new version of an item now, from the UI, the CLI or a script. | `sietch push minecraft/adventure` |
| **Job** | One piece of work on a device: a plan run, a push, a restore, a receive, a cleanup or a check. | |
| **Queue** | The jobs running and waiting on a device, in order. | |
| **Priority** | Decides the order of jobs: **urgent** (pushes, restores), then **normal** (plan runs, receives and cleanups), then **background** (checks). A job gets its priority from its plan (or item), and it can be changed for that one job. Within a priority, jobs run in the order you set. | |
| **Retention** | Which snapshots a plan keeps. A **cleanup** job removes the rest. | 24 hourly, 7 daily, 4 weekly, 12 monthly |
| **Pin** | Marks a snapshot that retention never removes. | |
| **Held** | A run with so many changed or unreadable files that it may be ransomware or a mistake. Cleanup keeps everything before it until you release it. | |
| **Hook** | A command run before and after a backup or push. | tell Minecraft to save and pause (RCON) |
| **Condition** | When a plan waits instead of running. | on battery, metered network |
| **Stale** | A plan or device with no successful run for longer than it should have. | |
| **Inbox** | Where sietch tells you what happened, with buttons to act on it. | "b2-hourly failed on the laptop" |
| **Plugin** | A WASM add-on that adds a storage provider, a password manager, a notification channel, ... Shipped plugins are built the same way as anyone else's. | `b2`, `1password` |
| **Secret reference** | Where a password lives. sietch never stores the password itself. | `op://sietch/b2/password` |
| **Restore** | Putting files from a snapshot on disk, on any computer: to a new folder, or where they came from. | |
| **Download** | Getting files from a snapshot in the browser: one file, or a folder as a zip. | |
| **Preview** | The rules applied to your files, shown as a tree: each path is *in*, *out*, *partly* in, or *not selected*, with the rule that decided it. | |

restic's own words (`forget`, `prune`, `check`, `tag`, repository) stay
inside sietch's code and logs; the UI says cleanup, check, label and
destination.

## Current situation

- **Laptop** (CachyOS/Arch): the first device.
- **The family's other computers**: next, once one computer works end to end.
  They run Linux, macOS and Windows; Linux comes first
  ([ADR 0007](docs/adr/0007-linux-first-then-macos-and-windows.md)).
- **Storage**: local disks and network shares first, then Google Drive (M6:
  plenty of space comes with a subscription), then B2; all become storage
  plugins ([ADR 0008](docs/adr/0008-storage-providers-as-plugins.md)).
- **Home lab**: down for migration to NixOS. When it's back it gets a NixOS
  module and may run an append-only gateway.
- **Existing backups**: the only thing in B2 today is phone apps backing up
  photos. sietch starts fresh, with its **own bucket(s)**, and never touches
  the phone-app buckets.
- **Password manager**: 1Password.
- **Network**: Tailscale tailnet.

---

## Architecture

```
 ┌──────── laptop: sietch daemon ────────┐      ┌──────── desktop: sietch daemon ───────┐
 │ rules → walk → backup (rustic)        │      │ ... the same ...                      │
 │ receive ← restore (rustic)            │      │                                       │
 │ shared.db ⇄ records   local.db        │      │ shared.db ⇄ records   local.db        │
 │ scheduler · queue · notifier · UI+API │      │                                       │
 └───────┬─────────────────────▲─────────┘      └──────────▲────────────────┬───────────┘
         │ snapshots, records  │ records of every device   │                │
         ▼                     │                           │                ▼
 ┌──────────── destinations (USB disk, NAS share; B2 and more through plugins) ────────┐
 │ one restic repository each: snapshots of every device + sietch/<device>/*.rec       │
 └─────────────────────────────────────────────────────────────────────────────────────┘
       live link over Tailscale (later, optional): live progress, commands, copies at home
```

- **No server.** The destinations are the only place every device reaches;
  devices meet there. Any single computer with its keys can show, and get back,
  everything.
- **One writer per piece of data.** A device writes only its own snapshots and
  records; settings have their own rule (newest edit wins). Nothing written is
  ever changed, so a device can read while another writes, with no
  coordination ([ADR 0006](docs/adr/0006-shared-state-as-sqlite-records.md)).
- **Local data is a copy.** `shared.db` and `local.db` can be rebuilt from the
  destinations; losing a computer loses nothing but its unbacked-up files.

One binary, `sietch`:

| Command | What it is |
|---|---|
| `sietch daemon` | Runs on every computer (a systemd user service on Linux; launchd and a Windows service later). Scheduler, queue, rule engine, backups, receives, record sync, notifications, API and **UI**. |
| `sietch <cmd>` | CLI: `status`, `run`, `queue`, `explain`, `restore`, ... Talks to the local daemon over a unix socket. |

### Interfaces: UI first, CLI for everything

The family mostly uses the **UI**, but **everything the UI can do, the CLI can
do too**.

- **One protocol**: `sietch-proto` defines a typed `Request`/`Response` enum,
  plus the views and events. The CLI sends it over the unix socket; the web
  UI uses the same types over HTTP. The UI has no private logic, so the CLI is
  never missing anything.
- **CLI parity is enforced**: every `Request` variant has a CLI command, and a
  test checks this. The CLI reference (`docs/reference/cli.md`) is generated
  and also checked by a test.
- **Machine-readable output**: `--json` on every CLI command.
- Rough CLI shape:
  - `sietch status`, `sietch devices`, `sietch queue [ls|move|prio|cancel|retry|pause]`
  - `sietch run <plan>`, `sietch push`
  - `sietch rules [ls|add|edit|mv|rm|explain|preview|test]`
  - `sietch plans ...`, `sietch dest ...`, `sietch receive ...`
  - `sietch snapshots ...`, `sietch runs`, `sietch ls [--run N]`,
    `sietch history <path>`, `sietch compare <path> --from --to`,
    `sietch restore ...`, `sietch copy ...`, `sietch dump ...`
  - `sietch sync`, `sietch invite`, `sietch join`
  - `sietch secrets check`, `sietch notify test`
  - `sietch plugins ...`, `sietch config [diff|history|revert]`

### How it's built (borrowed from silt)

The code is structured the way [silt](https://github.com/Urcra/silt) is:

**A Cargo workspace with three kinds of crates.**

- **Pure crates**: no I/O. They hold the logic, are unit-tested without
  mocks, and also build for `wasm32`; the gate checks that.
- **Shell crates**: do the I/O around the pure crates ("functional core,
  imperative shell").
- **Wiring crates**: put everything together into the daemon, the CLI and
  the binary.

| Crate | Kind | Job |
|---|---|---|
| `sietch-types` | pure | Ids and newtypes: `DeviceId`, `PlanId`, `JobId`, `SnapshotId`, `SecretRef`, `ByteSize`, ... |
| `sietch-config` | pure | Config schema, validation, and edits through `toml_edit` that keep comments |
| `sietch-rules` | pure | The rule engine: parse, evaluate on file metadata, explain, preview. **Also built for the browser**, so the rule editor previews changes instantly. |
| `sietch-sched` | pure | Schedules, conditions, catch-up, retention, and queue ordering as a state machine (`Queue::push/move/next/...`) |
| `sietch-proto` | pure | `Request`/`Response`, views, bus events, `PROTOCOL` version |
| `sietch-catalog` | pure | The record format (sealing, opening, the chain), device and record keys, and the diff from a snapshot listing to file versions ([ADR 0010](docs/adr/0010-records-keys-and-sync.md)) |
| `sietch-plugin` | pure | Plugin manifests, capabilities, grants |
| `sietch-plugin-api` | SDK | WIT world `sietch:plugin@1` and the Rust SDK for plugins (`wasm32-wasip2`) |
| `sietch-store` | shell | SQLite: `shared.db` (records in and out, sync positions, plan status, the catalog; [ADR 0006](docs/adr/0006-shared-state-as-sqlite-records.md)) and `local.db` (jobs, queue, caches), and their migrations |
| `sietch-walk` | shell | Parallel filesystem walk feeding `sietch-rules`, pruning subtrees as it goes |
| `sietch-repo` | shell | Owns `rustic_core`: backup from the walk's list, list, read, restore, cleanup, check; progress and cancel; the storage trait (the plugin interface) adapted to rustic's backend, with the native `local` plugin ([ADR 0005](docs/adr/0005-storage-through-rustic.md), [ADR 0008](docs/adr/0008-storage-providers-as-plugins.md)) |
| `sietch-secrets` | shell | Resolves secret refs (1Password first), in-memory TTL cache |
| `sietch-os` | shell | Everything that differs per platform: running as a service, power and metered state, sleep inhibition, desktop notifications, the OS keychain, native paths, the local socket or pipe, Tailscale LocalAPI. Linux first (D-Bus, systemd); macOS and Windows later. The only crate where platform-specific code goes. |
| `sietch-plugin-host` | shell | wasmtime host, granting only what each plugin was given |
| `sietch-web` | wiring | The embedded web UI (`web/dist`), built by its `build.rs` when missing (`SIETCH_SKIP_WEB=1` embeds a placeholder) |
| `sietch-daemon` | wiring | Core, API, bus, record sync, notifications |
| `sietch-cli` | wiring | The `sietch` binary: CLI + daemon |

**The daemon core is a single owner.** One `Core` task owns the state: the
queue, running jobs and plan status. Everything reaches it as an `Event`:
API requests, timer ticks, job progress, a finished walk, records from other
devices. Long work (backups, walks, record sync) runs **off the core** and
sends its result back as an event; requests that touch a repository
(`dest ls`, `snapshots`) are answered on threads of their own, so the UI
stays fast while a backup runs. There are no locks around the queue, and its
rules live in `sietch-sched` and are tested there.

**Jobs run in worker processes** ([ADR 0009](docs/adr/0009-the-daemon-and-its-workers.md)).
The daemon starts `sietch worker` for each job, hands it the job and the
destination password on stdin, and reads JSON-line progress and the result
from its stdout. Cancelling kills the worker; a worker exits when the daemon
goes away. Every CLI command but the rule tools (`rules`, `explain`,
`preview`) asks the daemon, and `run`, `cleanup` and `restore` queue a job
that `--wait` follows to the end.

**The daemon starts on demand.** A `sietch.socket` systemd unit (socket
activation) means `sietch push --wait` from a script starts the daemon if it
isn't running. Jobs live in `local.db`, so a restart picks up the queue where
it left off: a job that was running starts again, first. The units are in
`dist/systemd/`, and `sietch daemon install` writes them for the installed
binary.

**Tests inject the clock and conditions.** With `SIETCH_TEST_CLOCK` (a file
holding unix seconds) the daemon takes the time from that file, and
`SIETCH_TEST_CONDITIONS` (a JSON file) its AC power and metered state;
`SIETCH_TEST_READ_LIMIT` slows workers' reading so a test can cancel or kill
a backup while it runs. An end-to-end test drives schedules, catch-up,
conditions, the queue and a killed daemon with them.

**Live updates use one WebSocket per browser tab.** `GET /api/events` sends
every tab every change (`status`, `queue`, `devices`, `destinations`,
`config`); there are no topics to subscribe to. Changes **say what changed**,
and the browser re-fetches. The exception is job progress, which is small and
frequent and carries its data. After a `lagged` change, the browser
re-fetches everything. Requests go to one route, `POST /api/request`, with
the same envelope as the unix socket
([ADR 0013](docs/adr/0013-web-ui-api-and-sign-in.md)).

**Types are generated, not copied.** `web/src/api.generated.ts` is generated
from `sietch-proto`, and a test fails when it's out of date.

**Engineering conventions:**
- `thiserror` in libraries, `er` in binaries; newtypes; `#[expect]` over
  `#[allow]`.
- `unsafe` is denied everywhere.
- Conventional Commits; changelog entries as files in `changes/`.
- One `scripts/gate.sh` (fmt, clippy, tests, the wasm build of the pure
  crates, generated-file checks), run by CI on every PR.
- Tests back up to local repositories with rustic, and **every repository a
  test writes is checked and restored with plain `restic`**, so the format
  stays open. Tests with several devices use a separate `SIETCH_HOME` and
  config folder per device, sharing one destination folder.
- Significant decisions are ADRs in `docs/adr/`; the decision log below
  points to them.

### Devices and shared state

Every computer keeps `shared.db`: a copy of every device's catalog, status
and settings. Devices change it only by publishing **records** and applying
everyone's records ([ADR 0006](docs/adr/0006-shared-state-as-sqlite-records.md);
tables and sync in [docs/shared-state.md](docs/shared-state.md)).

- **Publishing**: a device records its changes to its own rows in a SQLite
  session and, after each run (and each settings change), writes them as a new
  numbered record to every destination: compressed, encrypted with a key
  derived from the repository key, signed with the device's key.
- **Syncing**: before showing anything from other devices, and on a timer, a
  device lists each device's records it hasn't applied yet, checks them, and
  applies them in order. A new device starts from each device's latest
  checkpoint.
- **Last seen**: every record carries the device's status, and a device with
  nothing to record writes one every six hours, so "last record" is also
  "last seen". A device not seen for two days, or a plan a day past due
  without a success, is **stale**, and every other device notices.
- **Acting on another device**: each device's settings are its own; another
  device shows them and never changes them. Live commands (run now, cancel,
  show progress) need the live link (later).
- **Mixed versions**: records and tables carry a schema version. Tables only
  gain columns; a device that meets a newer schema asks to be updated instead
  of applying it.

### Devices and keys

How it's built is in [ADR 0011](docs/adr/0011-devices-and-read-keys.md).
There are no accounts, roles or administrator: it is one person's
computers, and each is its own.

- **Each device has its own repository** in each destination (`<dest>/<device>/`),
  which only it writes, under a password derived from its `device.key`
  (`sietch dest password <dest>` shows it, for plain restic or paper).
- **Pairing**: `sietch invite <device>` writes an invite file (mode 0600)
  holding:
  - the device id to join as;
  - the destinations, with their secret references, never password values;
  - the inviting device's public keys;
  - a one-time secret.

  The file travels however you like (later: a QR code, the live link). The
  new computer runs `sietch join <file>` (`--path` and `--password` where
  this computer differs) and publishes a join proof keyed by the secret.
  The inviting device checks it and lists the new device as a **peer**. A
  device trusts the devices it paired with and the devices they list.
- **Read keys**: each device gives every device it trusts a restic key to
  each of its own repositories, sealed to that device's encryption key.
  With it, the other device reads its records (catalog, status, settings),
  browses its files and restores from it, also while it is off.
- **A lost or stolen device**: `sietch devices rm` on any other device. Every
  device then deletes the lost one's read keys from its repositories, and
  its later records don't count. restic has no read-only keys, so a device
  that was paired may have kept repositories' master keys; files it could
  read may stay readable to it. A new repository is the only full answer.
- **Settings** stay on their device. `sietch config show --device`,
  `sietch rules ls --device` and `sietch status --device` show another
  device's, read-only.

### Access and auth

- The API and UI listen on `127.0.0.1` (port 7457, or any free one) and a
  unix socket. Every computer has the whole catalog, so each person uses the
  UI on their own computer.
- **`sietch ui` signs the browser in** with a one-time link (five minutes)
  that sets a cookie derived from the device key. Requests must name the
  server in `Host` and come from its `Origin`, so other websites and DNS
  rebinding can't use it
  ([ADR 0013](docs/adr/0013-web-ui-api-and-sign-in.md)).
- Opening another computer's UI goes through **`tailscale serve`** (HTTPS with
  a real certificate, at `https://<host>.<tailnet>.ts.net`), and
  **authorisation uses Tailscale identity**: the daemon asks tailscaled who is
  calling (LocalAPI `whois`) and checks it against an allow-list. No
  passwords to manage.
- The CLI uses the local unix socket (file permissions = auth).

### Storage and safety

- **Destinations are shared, repositories aren't.** Each device has its own
  restic repository in each destination, so devices back up at the same time
  without locks, and a device can't change another's backups through sietch.
  Identical files on two computers are stored twice.
- **Devices only add**, where the provider can enforce it. With the B2
  storage plugin, each device gets an application key **without the
  `deleteFiles` capability**, plus a bucket lifecycle rule that keeps hidden
  versions for N days: deletes become "hide", which can be undone. rustic
  backups write only new files, so they work with such keys. **Local folders
  don't protect against ransomware**: a device that can write a folder can
  delete from it, and sietch accepts that. They protect against dead disks,
  lost computers and mistakes.
- **Each device cleans up and checks its own repository**, by its own
  retention (rustic's two-phase prune: mark, then delete on a later run). No
  other device writes there.
- **Retention means what it means in restic**: `daily = 7` keeps the newest
  snapshot of each of the last 7 days that have one, judged per device
  (host), and only among the plan's own snapshots. A retention that keeps
  nothing is a config error, not a way to delete everything.
- **Held runs**: a run where at least `[safety] share` percent (50) of the
  plan's files changed, went or became unreadable since its last run, and
  at least `[safety] files` (20) of them, is published as **held** and
  raises an alert. Cleanup keeps every snapshot before a held run until its
  device releases it (`sietch runs release`, or from the Inbox, which shows
  what changed). See [ADR 0017](docs/adr/0017-held-runs-and-alerts.md).
- **Same chunker everywhere**: every destination of a setup is created with
  the same chunker parameters, so equal files get equal chunks (and an equal
  content hash in the catalog) in every destination, and snapshots can be
  copied between destinations. `sietch dest init` takes them from the first
  destination (by name) that already holds a repository, and refuses while
  another can't be reached, unless told that one holds none.
- **No folder on a missing disk**: a `local` destination's folder is created
  only inside a folder that exists, so an unplugged disk is reported as
  unreachable instead of filling the system disk.
- **Gateway (later)**: the home lab runs an append-only REST server; devices
  back up through it over the tailnet, and only it holds provider keys. It
  points at the same repositories, so adding it needs no migration.
- **Destinations without add-only keys** (local folders, Google Drive) are
  only as safe as the least safe device that writes them. Ransomware
  protection needs at least one add-only destination.

### Being away from home

- Conditions on plans: `ac_power`, `metered` (NetworkManager's metered flag
  over D-Bus), `on_network` (SSID / tailnet reachability), time windows.
- Bandwidth limits per destination and per network (e.g. tight on a phone
  hotspot, unlimited at home).
- Catch-up: if a run is missed (asleep, offline, conditions not met), it runs
  as soon as conditions allow. Long gaps make the plan stale.
- `systemd-inhibit` stops the computer sleeping while a backup runs (lid close
  is configurable).

### Platforms

Linux first, then macOS and Windows
([ADR 0007](docs/adr/0007-linux-first-then-macos-and-windows.md)). A platform
is supported once it runs the whole product.

- **Portable paths above the OS**: rules, the catalog, records, receives and
  the protocol use `/`-separated absolute paths, with a Windows drive as the
  first component (`/C/Users/anna/Documents`); `~` is the home folder
  everywhere. Only shell crates convert to native paths.
- **Case** is a property of the device: matching is case-insensitive on
  Windows and (by default) macOS, and receiving onto such a device reports
  paths that would collide.
- **Names a platform can't hold** (`:` on Windows, `CON`, ...) are reported
  when receiving or restoring, not renamed silently.
- **Per-platform parts** live in `sietch-os`: the service (systemd, launchd, a
  Windows service), power and network state, notifications, the keychain,
  sleep inhibition, config and data folders, and the local API transport (a
  unix socket; a named pipe on Windows).
- **Hooks** have a form per platform (shell; PowerShell on Windows).
- **CI** builds and tests the pure crates and the walk on all three from M2
  on, so Linux-only assumptions are caught when they're written.

---

## Domain model

```
Rule* ──picks──> files ──routed to──> Plan ──runs──> Run ──> Snapshot ──in──> Destination
Receive* ──picks──> another device's FileVersions ──restored as──> Copies
Namespace ──< Item ──push──> Version (= Snapshot) ──in──> Destination(s)
Device ──publishes──> Records ──applied into──> shared.db (catalog, status, settings)
```

See [The words](#the-words) for what each term means to a user; this section
is how they're modelled.

- **Destination**: *where*. A restic repository shared by the setup, reached
  through a storage plugin: `local` for a folder (`/run/media/me/usb/sietch`,
  `/mnt/nas/sietch`), or a provider's plugin (`b2`, bucket `my-bucket`).
- **Plan**: *how*. One device's backup to one destination: schedule,
  retention, conditions, job priority, hooks, bandwidth.
- **Rule**: matches files; includes/excludes them and routes them to plans.
- **Receive**: which files of which device this computer wants, and where.
- **Namespace / Item / Version**: see [Items](#items-namespaces-and-versions-i-just-made-a-new-version-of-a-thing).
- **Job**: a unit of work in a device's queue: plan run, push, restore,
  receive, download, cleanup, check.
- **Run**: one plan run and its snapshot, with counts of new, changed and
  removed files, and whether it is held.
- **FileVersion**: a catalog row: device, plan, path, the runs it was current
  for, size, mtime and content hash. Powers browsing, history, comparisons and
  receives.

```toml
# shared: the same on every device
[destination.usb]
plugin   = "local"                       # shipped; native until the plugin host
path     = "/run/media/me/usb/sietch"
password = "op://sietch/usb/password"

[destination.b2]                         # later: the B2 storage plugin
plugin   = "b2"
bucket   = "my-bucket"
path     = "sietch"
keys     = "op://sietch/b2-{device}/key" # each device's own add-only key
password = "op://sietch/b2/password"
bwlimit  = { default = "0", metered = "500k" }

# this device's plans
[plan.b2-hourly]
destination = "b2"
schedule    = "hourly"
retention   = { hourly = 24, daily = 7, weekly = 4, monthly = 12 }
when        = { metered = false }
priority    = "normal"                 # default; jobs from this plan start here

[plan.usb-daily]
destination = "usb"
schedule    = "daily 03:00"
retention   = { daily = 14, weekly = 8, monthly = 24, yearly = 5 }
when        = { ac_power = true }
ping        = "op://sietch/healthchecks/usb-daily"   # or an https:// URL

# when a run is held (ADR 0017); these are the defaults
[safety]
share = 50                             # percent of the plan's files
files = 20                             # and at least this many

[notify]
desktop = true                         # alerts as desktop notifications
```

---

## Rule engine

Selection *and* routing are rules. There are no separate include/exclude
lists. Rules are evaluated in list order; when several rules match a file,
the last match wins. Each rule also has a **name** for display in the UI and
`explain`. The reference for people writing rules, with an example of every
part, is [docs/rules.md](docs/rules.md).

```toml
# 1. broad picks
[[rule]]
name   = "documents"
match  = "glob:~/Documents/**"
action = "include"
to     = ["b2-hourly", "usb-daily"]

[[rule]]
name   = "pictures"
match  = "glob:~/Pictures/**/*.{jpg,jpeg,heic,raw,cr3}"
action = "include"
to     = ["usb-daily"]                     # big stuff only to the USB disk

[[rule]]
name   = "minecraft worlds"
match  = "glob:~/mc-server/instances/*/**"
action = "include"
to     = ["b2-hourly", "usb-daily"]     # the save-and-pause hook is on the item

# 2. then deselect
[[rule]]
name   = "build output"
match  = 're:/(node_modules|target|\.venv|__pycache__)(/|$)'
action = "exclude"

[[rule]]
name   = "old downloads"
match  = { all = ["glob:~/Downloads/**", "older:30d"] }
action = "exclude"

[[rule]]
name   = "huge or marked"
match  = { any = ["size>4G", "marker:.nobackup", "marker:CACHEDIR.TAG"] }
action = "exclude"
```

### Semantics

- **Default exclude**: nothing is backed up unless a rule includes it.
- **The last matching rule wins** for include/exclude (like `.gitignore`).
  Every rule has a distinct position in the list, so there are no ties.
- **Plans** also use last-match-wins: the last matching rule with `to` sets
  the list, and `to_add` / `to_remove` adjust it instead of replacing it.
- **Rules only select and route.** Hooks belong to plans and items, and
  retention to plans: restic keeps or removes whole snapshots, so a rule
  can't give part of a plan its own retention.
- **A rule that matches a folder covers everything inside it.** A path's
  rules are those matching it or any folder above it, and the last of them
  wins. So `name:target` excludes everything in `target/`, and a later rule
  can still re-include one file in there.
- **Rules without an `action`** only change routing (`to`, `to_add`,
  `to_remove`). Exclude rules can't route. An included path whose rules name no plan goes nowhere, and
  preview and explain say so.
- **Excluded folders aren't looked into**, unless a *later* include rule
  could match something inside. The walk checks that from each rule's glob
  prefix; a regex or plugin matcher is assumed to possibly match, so it keeps
  the walk going. Re-including a file under an excluded folder therefore
  works, at the cost of walking that folder.
- **Where the walk starts**: the literal folder before the first wildcard of
  each include rule's glob (`~/Pictures` for `glob:~/Pictures/**/*.jpg`).
  Include rules that can match anywhere (`name:*.pdf`) only apply inside
  those folders, or inside a path given to `sietch preview`.
- **Rules don't set job priority.** That comes from the plan.
- Matchers:
  - `glob:`: absolute path; starts with `/`, `~/` or `**`; `~` expands;
    `*` stays within one folder, `**` crosses folders; `{a,b}`.
  - `re:`: Rust `regex` on the absolute path.
  - `name:`: glob on the file name.
  - `size>`, `size<`: binary units (`4G` = 4 GiB), as restic uses.
  - `older:`, `newer:`: `s`, `m`, `h`, `d`, `w`, `y` (`30d`).
  - `type:file|dir|symlink`.
  - `marker:<file>`: the folder contains that file.
  - `gitignored`: a `.gitignore` in the folder or above ignores it.
  - `plugin:<name>/<matcher>`: matchers provided by plugins (later).
  - Combinators: `all`, `any`, `not`.
  - Size and age only match files and symlinks, and `not` never matches a
    folder. Since a folder's rules cover its contents, these would otherwise
    sweep whole trees in by accident: `{ all = ["glob:~/Downloads/**", { not
    = "name:*.pdf" }] }` must not exclude a subfolder full of PDFs.

```toml
# Rule tests: run by `sietch rules test`, and before every rule edit.
[[test]]
name   = "documents go everywhere"
path   = "~/Documents/letters/a.odt"
expect = "include"                   # or "exclude": out or not selected
to     = ["b2-hourly", "usb-daily"]

[[test]]
path    = "~/Documents/vm/"          # a trailing / makes it a folder
markers = [".nobackup"]              # also: kind, size, age, gitignored
expect  = "exclude"
```

Tests describe their path instead of reading it from disk, so they run the
same in the browser. An edit that makes a passing test fail isn't saved.

### Rules in the UI

The rules page is the centre of the UI. It shows the rules and lets you edit
them.

- **Rule list**: an ordered list in evaluation order (1, 2, 3, ...), so rules
  lower down win over earlier ones. Each row shows its **position** (a button
  opening the position menu: move to top, move up/down, move to bottom),
  up/down arrows, the name, the matcher, the action, routing,
  plus live stats ("matches 12,345 files / 8.2 GB"). Reordering works the same
  way as the queue; no dragging anywhere in the UI. Enable/disable,
  duplicate, delete.
- **Rule editor**: a matcher builder (glob / regex / size / age / marker /
  combinators) with validation as you type (bad regex, glob that matches
  nothing) and a small "matches here" sample list.
- **Preview tree**: the file tree with the verdict on every node
  (in / out / partly / not selected), which plans it goes to, and **which
  rule decided it**, by position and name. Clicking a node jumps to that
  rule. Folders show included/excluded totals. This is where "glob, then
  deselect" is easy to check.
- **Explain**: a search box: type a path and see every rule that matched, in
  order, the final verdict and the routing.
- **Plan view**: the same tree filtered to one plan, i.e. "what goes to B2?".
- **Tests**: path → expected verdict/routing; shown green or red, and run on
  every save.
- **Save = review a diff**: edits are staged; you see what changes (files
  added/removed per plan, size delta) and the config diff before saving.

As built (M11): the page loads the rule engine as WebAssembly
(`sietch-wasm`), so the list, validation, edits and tests follow every
keystroke without the daemon. Edits are staged in the page; the preview tree
and explain ask the daemon, which walks the disk with the staged files in
place of the ones on disk. Saving opens the review (files per plan before
and after, the config diff, a description for the history) and is disabled
while a test that passes now would fail. The history card lists past changes,
each with "Go back". See [ADR 0015](docs/adr/0015-rules-in-the-browser.md).

CLI equivalents: `sietch rules ls|add|edit|mv|enable|disable|rm`, `sietch
explain <path>`, `sietch preview [--plan p] [path]`, `sietch rules test`,
`sietch config set|history|revert`.
Rules move only within the file they're written in (`sietch.toml` or a
`conf.d/` file); their positions count across all files, in file order.

### From rules to a backup

The walk is the only filter ([ADR 0005](docs/adr/0005-storage-through-rustic.md)).
For each plan, sietch walks the roots in parallel, evaluates the rules, and
hands rustic exactly the files and folders the plan gets, in sorted,
depth-first order. There are no restic excludes or exclude files, so nothing
has to be escaped or translated.

- The snapshot's `paths` are the plan's roots that hold anything selected.
  It is tagged `sietch:plan=<plan>`, and the latest snapshot with the same
  host and tag is the parent.
- Folders above selected paths are added with their real metadata, so a file
  kept inside a left-out folder restores into a folder that looks like the
  original.
- Metadata comes from rustic's own mapping, read right before each file is
  backed up, so snapshots match `restic backup`'s (symlinks stay symlinks).
- `sietch run` exits with 3 when some paths couldn't be read: the snapshot
  exists, without them.
- Unchanged files (same size, mtime and inode as in the parent) aren't read
  again.
- A file that disappears between the walk and the backup is skipped and
  counted; one that appears is picked up by the next run.
- Copies received from other devices are left out, so they aren't backed up
  again as this device's files.
- The same walk produces the counts for mass-change detection.

---

## Receiving

A computer can hold read-only **copies** of other devices' files. They come
from the off-site backups, so the device they come from can be off, lost or
broken.

```toml
[[receive]]
name  = "family photos"
from  = "desktop"                            # a device
match = "glob:/home/anna/Pictures/family/**" # in the other device's paths
into  = "~/Family/Photos"                    # where the copies go here

[[receive]]
name  = "kids' school work"
from  = "kids-pc"
match = { all = ["glob:/home/kid/School/**", "newer:1y"] }
into  = "~/Family/School"
```

As built in M8 ([ADR 0016](docs/adr/0016-receiving.md)):

- **Receive rules use the rule language** on the other device's catalog:
  paths (written in full: `~` would be this computer's home), kinds, sizes
  and ages. Matchers that need the other device's disk (`marker:`,
  `gitignored`) can't be used. A receive starts from exactly one folder, and
  two receives can't share a folder here.
- **`into`** replaces the match's literal folder (`/home/anna/Pictures/family`)
  with the local folder.
- **`sietch receive add desktop:/home/anna/Pictures ~/Pictures`** writes the
  rule (`--name`, `--match` for more); `receive ls`, `receive run [name]`
  and `receive rm <name> [--keep]` follow. In the UI: Files → "Copy to this
  computer…" → "Keep it up to date", and the "Received here" list on
  Devices.
- **One-off copies** (`sietch copy desktop:/home/anna/Taxes/2025 ~/Taxes`,
  or "Copy to this computer…" → "Once") restore the file or folder from the
  latest run that has it, into the folder under its own name, and never over
  a file of the same name.
- **The daemon queues a receive** when it is new or its rule changed, when
  the other device has a newer run, or 15 minutes after a failure. The job
  restores what's missing or newer from each plan's latest run into
  `<into>/.sietch-receiving` and renames each copy into place. It works with
  the other device off.
- **Copies are read-only** and recorded in `received` in `shared.db` (local
  to this device), so the UI shows them and backups leave them out, with the
  folders that hold only copies.
- **A receive never overwrites a file it didn't put there.** A file of this
  computer's own in the way, or a copy changed here, is left alone and shows
  in the inbox; a changed copy stops being a copy. A file already there that
  is the wanted version is adopted; a copy deleted here is fetched again.
  Copies the rule no longer wants are deleted.
- **Stopping a receive** deletes its copies (only them), or with `--keep`
  ("Keep them") leaves them as ordinary files. A turned-off receive
  (`enabled = false`) keeps its copies as they are.

---

## Items, namespaces and versions ("I just made a new version of a thing")

Things you want explicit versions of (a Minecraft world, a board's production
files) are **registered first** as an **item** in a **namespace**. After that,
each **push** of the item makes a new **version**.

```toml
[namespace.minecraft]
hooks       = ["minecraft-rcon"]
to          = ["b2", "usb"]            # destinations
keep        = "all"                    # or { last = 10 }

[item."minecraft/adventure"]
paths      = ["~/mc-server/instances/adventure"]
leave_out  = ["logs/**"]
# hooks, to and keep come from the namespace unless set here
```

```sh
sietch item add minecraft/adventure ~/mc-server/instances/adventure --leave-out 'logs/**'
sietch push minecraft/adventure --label pre-update --note "before adventure-26.2" --wait
sietch item versions minecraft/adventure
```

- **Registration is required.** `sietch push minecraft/advneture` (typo) fails
  with "not a registered item", so a script can't create stray items.
- **Versions number themselves** per item (v1, v2, ...). The label and note
  are optional and can be edited afterwards.
- **Items are separate from rules.** An item's paths, leave-out globs, hooks
  and destinations are its own. Plans may also back up the same files
  through rules; restic deduplicates, so that costs no extra space.
- **Retention**: an item keeps every version by default (`keep = "all"`), or
  the last N. Plan retention never removes item versions.
- **Storage**: a version is a restic snapshot in each of the item's
  destinations, tagged `sietch:item=minecraft/adventure` and
  `sietch:version=4`. Labels, notes and the version counter are in the catalog
  (records), and are also written as tags so a destination alone can be
  restored from.
- A push is an **urgent** job. `--wait` returns once the version is uploaded
  everywhere and exits non-zero on failure, so `mc-up` can do
  `sietch push ... --wait && next-step`.
- Items belong to the device whose files they are; other devices see their
  versions in the catalog and can restore them.
- Namespaces are one level deep (`namespace/item`). Nested namespaces can be
  added later if needed.
- UI: an **Items** page lists namespaces and their items; an item's page lists
  its versions with download and restore.

### Hooks

Hooks run before and after a backup, e.g. to make sure an application's data
on disk is consistent while it is copied.

```toml
[hooks.minecraft-rcon]
# RCON = Minecraft's remote console protocol; tells the server to flush and pause saving
pre     = ["rcon -a localhost:25575 -p {{secret:op://sietch/minecraft/rcon}} save-off",
           "rcon ... save-all flush"]
post    = ["rcon ... save-on"]   # always runs, even if the backup failed
timeout = "2m"
```

A hook can also be a plugin, instead of a shell command.

---

## Schedules

A plan's `schedule` says how often it runs; `sietch-sched` decides when it
is due from the plan's history, the time and the time zone.

- `every 30m`, `every 2h`, `every 3d` (`hourly`, `daily` and `weekly` are
  `every 1h`, `1d` and `7d`): counted from the start of the last run.
- `daily 03:00`, `weekly sun 03:00`: the first such local time after the last
  run. A time skipped by a clock change runs just after it; a time that
  happens twice runs the first time.
- `manual`: only when someone asks.
- A plan that has never run is due at once.
- **Catch-up:** runs missed while the computer was asleep or off are due
  once, when it wakes, however many were missed.
- **Failures retry with backoff:** 15 minutes, doubling up to 4 hours, never
  later than the next scheduled run.
- **Conditions** (`when = { ac_power = true, metered = false }`) make a due
  plan's job wait in the queue, without blocking the jobs behind it. A state
  sietch can't read (no battery, no NetworkManager) never makes a plan wait.
- A successful run of a plan with a retention is followed by a cleanup, at
  most once a day.

## Queue

- One queue per device (jobs run where the data is). Other devices see what
  ran in the catalog; seeing and changing another device's queue live comes
  with the live link (later).
- Ordering: by **priority** (urgent: pushes, restores; normal: plan runs and
  their cleanups; background: checks), then by **position** within a
  priority.
- **Where a job's priority comes from**: its plan (`priority = "normal"` by
  default), its item or namespace for pushes (`urgent` by default), restores
  are `urgent`, checks `background`. A cleanup gets its plan's priority.
- **Changing it for one job**: the position menu has "Priority for this job",
  which moves the job into that priority without changing its plan. The job
  shows "raised from normal" (or "lowered") until it has run.
- **Positions are shown and changed, not dragged.** Every waiting job shows
  its queue position (the order jobs will run in). It changes with move
  up/down, or from the position's menu: run next in its priority, move to
  the end, priority for this job. Positions move within a priority.
- Concurrency: one job per destination at a time, and two at once in all
  (to become a setting). (rustic needs no locks; the limit is about
  bandwidth and disk.) A job that can't start yet (its destination is busy,
  or a condition isn't met) doesn't hold up the jobs behind it.
- Operations: move up/down, run next in its priority, move to the end, cancel (the backup
  stops at once and the repository stays valid; data uploaded before the
  index was written is removed by the next cleanup), retry, pause
  or resume the queue. The CLI has them all: `sietch queue
  ls|move|prio|cancel|retry|pause|resume|wait`.
- Coalescing: a new trigger for a plan that is already queued doesn't add a
  duplicate.
- Pipelines: jobs can have follow-ups (plan run → cleanup; later ingest →
  plan run → mirror).

---

## Restore and download

Everything here works on any computer, for any device's files, with the other
device off: the catalog says what exists, and rustic reads it from the
destination.

- **Browse**: a device's folders as of any run (`sietch ls --run N`), or the
  newest run of each plan, from the catalog. `sietch runs` lists the runs;
  they're numbered per device, across plans.
- **File history**: the versions of one path through time, from the catalog,
  with each version's run, size and modification time. A text diff between
  versions comes later.
- **Compare**: two runs of one plan, below a path: the files added, removed
  and changed. A file changed when its version did, so no contents are
  read.
- **Download**: a file as it is, or a folder as zip or tar, streamed from
  the destination (`sietch dump`, `GET /api/download`). Nothing is staged
  on disk.
- **Restore to a path** on this computer. By default it restores to a new
  folder; `--in-place` puts paths back where they were, and needs explicit
  confirmation (`--yes`, or the UI's warning). Restores are `urgent` jobs.
  `sietch restore <snapshot> [path...] --to <folder>` refuses a folder that
  isn't empty, and puts each path at its full original path below it.
  Contents, modification times, modes and symlinks come back; ownership
  doesn't, so the files belong to whoever restores them.
- In the UI, the **Files** page has all of this: pick a device and a run,
  walk the folders, and from a file's menu see its versions, download it
  or restore it. See [ADR 0014](docs/adr/0014-getting-things-back.md).

---

## Secrets

Config only holds **secret references**. They are resolved at job time, kept
in memory only (with a short TTL cache to respect provider rate limits), and
handed to rustic in memory. They are never written to disk.

```
op://vault/item/field        1Password            (built in, first)
env://VAR · file:///path     escape hatches       (built in)
systemd-creds://name         systemd credential   (built in, Linux)
keychain://name              the OS keychain      (built in, with each platform)
<scheme>://...               anything else        (plugin)
```

What a device needs: its storage keys (add-only where the provider allows)
and its device key.

The device key is the one secret sietch writes itself: `device.key` in the
config folder (mode 0600), made on first start and kept with the config so a
device that loses its data stays the same device. It signs records, derives
the password of the device's own repositories, and opens the read keys other
devices sealed to it ([ADR 0011](docs/adr/0011-devices-and-read-keys.md)).
Losing it without a copy of the passwords (`sietch dest password`) loses
the device's backups.

### Native credential store and 1Password

- **Native OS credential store** (`systemd-creds --user` on Linux; OS keychains
  in M13) stays built in, never a plugin. It seals plugin bootstrap secrets on
  the machine (such as a 1Password service account token) without writing
  plaintext to disk, and serves as an optional local store on computers without
  a password manager.
- **User control over secret placement:** users choose where backup and
  destination secrets live. Someone using 1Password can keep every destination
  secret in 1Password and store only the 1Password service account token in the
  OS credential store.
- **Read-only and writable password managers are both first-class.** A
  read-only 1Password service account scoped to a dedicated `sietch` vault is
  safest for an always-on daemon. When a provider is read-only, onboarding
  shows newly created secrets once to copy into the vault, takes the `op://`
  reference, and verifies it live. When a provider supports writing (`store`)
  and has write permission, sietch can save new secrets directly.
- **No hand-edited systemd units:** sietch seals the bootstrap token into the
  OS credential store through the UI or CLI, passes it to the `1password`
  plugin at runtime, and verifies `op` availability and vault access live.
- Family computers without 1Password get their secrets through the invite,
  stored in the native OS credential store.

---

## Plugins (WASM)

Plugins are Rust crates compiled to **WASM components** (`wasm32-wasip2`) and
run with **wasmtime**. The interfaces are defined in **WIT**
(`sietch:plugin@1`, in `sietch-plugin-api`), so plugins in other languages are
possible but Rust is the first-class option.

**One plugin model** (as in silt's ADR 0104): sietch's own plugins (1Password,
ntfy, ...) are built exactly like anyone else's and are **embedded in the
binary**. They get no exceptions; if one needs something the API lacks, the
API grows. Shipped plugins can be turned off but not removed.

- **Each call runs in a fresh instance**, with its own data folder, limits on
  memory and time (wasmtime epochs), and nothing else.
- **A manifest** (`sietch-plugin.toml`) names the plugin's identity, its
  kinds, settings (a JSON Schema subset, with `secret` and bootstrap-secret
  fields), prerequisites (such as required CLI binaries on the daemon's
  `PATH`), an embedded Markdown setup guide, and capabilities, each with a
  reason shown when you enable or install it.
- **Sources**: shipped; a git URL pinned to a commit (built offline); a local
  folder for development (`sietch plugin dev ./x`, rebuilt on change).
  Updates are never automatic, and new capabilities need consent again.
- **Testing**: a stand-in host crate (`sietch-plugin-test`) lets plugins be
  tested with recorded HTTP; there's also a plugin template.

Plugin kinds (WIT worlds):

| World | Exports |
|---|---|
| `secret-provider` | `resolve(ref) -> secret`, `store(ref, secret)?`, `health()` |
| `notifier` | `send(event) -> result` |
| `matcher` | `matches(file-meta) -> bool` (rule engine) |
| `hook` | `pre(ctx)`, `post(ctx, outcome)` |
| `storage` | `list(prefix)`, `read(path, range?)`, `write(path, stream)`, `remove(path)` (may refuse: add-only), `create()`, `info()` ([ADR 0008](docs/adr/0008-storage-providers-as-plugins.md)) |
| `ingest` | `sync(account, dest-dir, progress)` (photos etc.) |

**Capabilities are explicit.** A plugin's manifest declares what it needs, and
the config grants it. Nothing is allowed by default.

```toml
[plugin.bitwarden]
source = "git+https://github.com/someone/sietch-bitwarden#v1.2.0"
grants = { http = ["vault.bitwarden.com"], command = ["bw"], secrets = ["op://sietch/bw-api-key/*"] }
```

The host provides these interfaces, each one filtered by the plugin's grants:

| Capability | What the host does |
|---|---|
| `http` | Outgoing requests to the granted hosts only. |
| `command` | Runs a program **named in the manifest** (e.g. `op`, `bw`, `icloudpd`) with arguments the plugin gives, and returns its output. The plugin itself never starts processes; the host does it for it. Its effect is opaque, and this is said at install. Many password managers and photo tools are only CLIs, which is why this exists. |
| `secrets` | Resolves only the granted secret refs. |
| `files` | Read or write only a granted folder (e.g. an ingest's destination). |
| `sign-in` | Runs an interactive sign-in (e.g. Google's OAuth) in the browser or CLI for the plugin and hands the resulting token to onboarding so the user can store or verify it. |
| `log`, `kv` | Logging and per-plugin state; always available. |

**Host-captured redacted diagnostics:** every host capability (`command`,
`http`, `sign-in`) records its execution trace (program or URL, exit or HTTP
status, full stderr or error body, duration, and resolved secret byte length)
and scrubs resolved secret values before returning diagnostics to the UI and
CLI. Rich debug output comes from the host for every plugin automatically.

**Self-onboarding plugins:** every `secret-provider` and `storage` plugin
exposes the same onboarding building blocks — its embedded Markdown setup
guide, prerequisite checks, declarative settings and bootstrap-secret fields,
live `health()` and reference tests, and optional `sign-in`. The UI and CLI
onboard shipped and third-party plugins through one flow.

Pure, native parts stay native: the `env://`, `file://`, `systemd-creds://` and
OS keychain secret refs, and desktop notifications.

**Until the plugin host lands (M12)**, 1Password, `gdrive` and ntfy are
compiled in behind the same Rust interfaces the WASM adapter implements. Then
they move into shipped plugins, without config changes. The `local` storage
plugin is native the same way; whether it moves into WASM is decided by
measuring throughput then.

---

## Notifications

Problems → **alerts** → the **inbox** and notifications
([ADR 0017](docs/adr/0017-held-runs-and-alerts.md)).

- **Alerts are records**: each device publishes its problems as rows of the
  shared `alert` table, one per kind and subject, so every computer's inbox
  shows every device's problems. A repeat of an open alert counts it
  (`count`, `last_at`) instead of adding another; fixing the problem
  resolves it; one that comes back starts again.
- **Kinds so far**: `plan_failed` (resolved by the next success),
  `run_held` (resolved by a release) and `check_failed` (resolved by a
  passing check). Stale plans and devices, broken config and receives that
  need looking at come from status, as before.
- **The inbox** lists them, held runs first, with **inline actions**:
  release a held run (with what changed), back up a failing plan now, check
  a destination again, try a receive again. Only the device a problem is on
  can act on it; others say who can.
- **Desktop notifications** (freedesktop, on the session bus) for alerts
  that are new or came back, on every computer that reads them, for every
  device. `[notify] desktop = false` turns them off.
- **Dead-man's switch**: if every computer is off, nobody notices. A plan's
  `ping` (a URL or a secret reference to one) is POSTed after every run, and
  `<url>/fail` with the error after a failure, as healthchecks.io takes
  them, so silence raises an alert from outside.
- **Later, as plugins**: other channels (ntfy shipped, email, Pushover,
  Gotify, Matrix, webhooks; Web Push with the phone milestone), routing on
  kind, device or plan, quiet hours and a daily digest; more kinds such as
  `secret.unavailable` and `quota.low`.

---

## Destinations

Each destination holds one restic repository per device. Getting the
same files to several destinations means routing them to a plan per
destination: independent repositories, so a corrupt or lost one doesn't
affect the other. Copying snapshots between destinations (rustic `copy`)
works too, because every destination shares chunker parameters.

Every destination is a storage plugin
([ADR 0008](docs/adr/0008-storage-providers-as-plugins.md)):
- **`local`** (shipped, first): a folder on a USB disk, or a NAS share
  mounted on each computer. Two computers share a destination through a
  share, or a disk moved between them.
- **Backblaze B2** (the first storage plugin, M12): a scoped application key
  per device without `deleteFiles`, plus a lifecycle rule keeping hidden
  versions; a separate key that can delete runs cleanups.
- **`gdrive`** (shipped, M6): a folder in My Drive (`sietch` unless
  `folder` says otherwise), reached with sietch's own small Drive client
  ([ADR 0012](docs/adr/0012-google-drive.md)). OAuth with access only to the
  files sietch creates (`drive.file`), 128 MiB packs so a repository is few
  files, uploads that stop at Drive's 750 GB daily limit and pick up where
  they left off on the next run, and deletes that go to the trash. Each user
  brings their own Desktop OAuth client (sietch does not ship a shared client);
  onboarding embeds [docs/google-drive.md](docs/google-drive.md) directly, runs
  sign-in inside the UI or CLI, and lets the user store or verify the refresh
  token reference in their chosen secret store. A plugin once the plugin host
  lands; no add-only keys, so not a defence against ransomware.
- **Others** as plugins (S3, SFTP, WebDAV, ...); an rclone plugin, with the
  `command` capability, reaches anything rclone supports.
- **Mirrors** (plain browsable files, later) may come back as a destination
  kind.

### Destinations in the UI

A Destinations page lists and configures destinations. First-run setup uses
the same "add a destination" flow.

- **List**: a card per destination with the provider, where the repository
  lives, whether it's reachable and its last check, space used, the plans and
  namespaces that use it, and whether its password reference can be read.
- **Add**: pick a storage plugin (`local`: a folder), enter or create its
  keys (B2: a key per device without `deleteFiles`), create the repository,
  generate its password into 1Password, and show the recovery kit.
- **Edit**: name and bandwidth limits, written through `toml_edit` and config
  history like rules.
- **Actions**: check now, and remove the destination, which is refused while
  a plan or namespace uses it.
- CLI equivalents: `sietch dest ls|add|init|check|rm`.

---

## Onboarding (Linux first)

The person setting up a household is assumed to be technically capable, so
onboarding aims for zero yak-shaving and full transparency rather than hiding
how things work. Every UI setup step has a matching CLI command on the same
protocol. Linux comes first; macOS and Windows follow in M13.

1. **One-command entry (`download → running daemon`):** running `sietch ui` or
   `sietch setup` on a fresh machine detects whether the systemd user daemon is
   installed and running. If not, it shows the exact steps (write units,
   `daemon-reload`, enable socket and service, optional `loginctl
   enable-linger`), runs them with confirmation while printing full output, and
   opens the browser straight into setup.
2. **Secret providers:** the native OS credential store (`systemd-creds --user`
   on Linux) works immediately. Users can enable a shipped password-manager
   plugin (starting with 1Password) or install a third-party plugin right in
   setup, seal its bootstrap token into the OS credential store, check
   prerequisites (such as `op` on the daemon's `PATH`), and run live `health()`
   and secret-reference tests before continuing.
3. **Destinations and in-flow sign-in:** each storage plugin renders its
   embedded setup guide inline (for `gdrive`, [docs/google-drive.md](docs/google-drive.md)),
   verifies secret references live, runs interactive sign-in right inside the UI
   or CLI, lets the user store new tokens in their chosen secret store (auto-save
   when writable, copy + live-verify when read-only), and creates the
   repository.
4. **First plan, recovery check, and first backup:** add a plan, review a
   recovery summary showing where each recovery-critical secret lives (flagging
   any kept only on this computer), and run and verify the first backup.
5. **Diagnostics everywhere:** every setup step, health check, and system check
   (`doctor`) exposes an expandable debug log and a copyable redacted
   diagnostic report (commands, endpoints, exit/HTTP status, full stderr/error
   bodies, timings, resolved secret byte lengths — never secret values).

---

## Photo ingest (later)

An **ingest** job pulls media from a cloud photo service into a local folder,
which the rules then route like any other files. Each ingest account belongs
to a **person**.

| Service | Mechanism | Caveats |
|---|---|---|
| iCloud Photos | [`icloudpd`](https://github.com/icloud-photos-downloader/icloud_photos_downloader) | Needs a 2FA re-auth about every 2 months → `ingest.needs_auth` notification and a code prompt in the UI. Needs "Access iCloud Data on the Web" turned on. |
| Google Photos | Scheduled **Google Takeout** export to Drive, which sietch downloads, unpacks and dedups | Since March 2025 the Photos Library API only exposes media the app created itself, so rclone `googlephotos` can't mirror a library. |

---

## Tech stack

- **Rust** (edition 2024):
  - tokio, axum (HTTP and WebSocket), `rusqlite` with the session extension
    (bundled SQLite), serde + toml/toml_edit, tracing → journald.
  - `rustic_core` (with `rustic_backend`'s local backend only) for
    repositories ([ADR 0005](docs/adr/0005-storage-through-rustic.md)), zstd,
    Ed25519 signatures and HKDF for records.
  - `globset` and `regex` for rules, `ignore` and `rayon` for parallel walks.
  - `wasmtime` (component model) for plugins, `zbus` for D-Bus (desktop
    notifications, NetworkManager, logind).
- **UI**: **React + Vite + TypeScript**, as in silt.
  - TanStack Query for data; invalidated by the `/api/events` WebSocket.
  - `sietch-rules` compiled to WASM for instant rule previews in the editor.
  - Embedded in the binary from `web/dist`; `sietch-web`'s `build.rs` builds
    it when missing. Needs Node 22 + pnpm to build.
  - UI work starts with mockups (empty, loading, error and full states; light
    and dark; phone width).
- **No external programs at runtime**: no `restic` or `rclone` to install
  (the rclone plugin is the exception). `restic` is a test dependency, to
  prove repositories stay readable.
- **Running as a service**:
  - Linux (first): a systemd user unit with lingering enabled; servers a
    system unit. `sietch.socket` (socket activation) + `sietch.service` with
    `Type=notify` and a watchdog, ordered after `network-online.target`.
  - macOS: a launchd agent. Windows: a Windows service. (M13)
- **Config**:
  - The files are `~/.config/sietch/sietch.toml` + `conf.d/*.toml`, and they
    are the source of truth on each computer.
  - The UI and CLI edit them through the API with `toml_edit`, so comments
    and formatting survive hand edits.
  - Every change is validated before it's written; a change that makes a
    rule test fail that passed before is refused. Each one is recorded in
    **config history**: `<config>/.history/<n>.json` keeps each file's text
    from before it, the newest 200 changes. `sietch config history|revert`
    and the UI's "Undo" and "Go back" put the files back as they were; going
    back is itself a change. See
    [ADR 0015](docs/adr/0015-rules-in-the-browser.md).
  - Every change is also published as a record, so every other computer
    shows this one's settings, read-only.
- **Nix**: `flake.nix` with the package, a NixOS module and a home-manager
  module, so the home lab can declare its config in Nix (the UI then shows
  Nix-managed config read-only).

## Milestones

See [ROADMAP.md](ROADMAP.md).

## Open questions

- **Google Drive sign-in from another computer**: sign-in runs in the UI or CLI
  on the computer being signed in, since Google redirects to `127.0.0.1`; how
  to sign in another computer remotely over Tailscale is open.
- **Storage plugin throughput**: pack files stream through WASM; measure it
  when the plugin host is built.
- **Windows paths in practice**: UNC paths, other drives, and long paths.
- **Overview with many devices and plans**: a grid of cards, or a table past
  some number?
- **Photo ingest**: should the phone-app photo buckets in B2 be an ingest
  source (read-only), and which apps write them?

## Decision log

| Date | Decision |
|---|---|
| 2026-12-04 | restic + rclone as the engine; Rust; one binary. (Engine superseded below by rustic.) |
| 2026-12-04 | No central server: every machine serves the UI and finds peers over Tailscale. Auth = Tailscale identity. (Devices now meet in the destinations; Tailscale is an optional live link.) |
| 2026-12-04 | Start laptop-only in direct mode (home lab is being migrated to NixOS). Gateway later. |
| 2026-12-04 | A rule engine drives selection *and* routing to plans. (Ordering superseded below.) |
| 2026-12-04 | Secrets: 1Password service account first; the bootstrap token in systemd-creds. |
| 2026-12-04 | Plugins: WASM components (wasmtime, WIT); built-ins are native and implement the same traits. |
| 2026-12-04 | Destinations: Google Drive + B2. |
| 2026-12-04 | A single admin uses the UI; other people only own ingest accounts. (Superseded below: the family uses the UI; one administrator.) |
| 2026-12-04 | B2 today only holds phone-app photo backups. sietch starts fresh in its own bucket(s) and never writes to those. |
| 2026-12-04 | The UI is the main interface; the rules page (list, editor, preview tree, explain) is its centre. |
| 2026-12-04 | API first; the CLI covers 100% of the API (enforced by a test); UI actions show their CLI equivalent. |
| 2026-12-04 | Rules are stored as TOML and edited through the UI/CLI (`toml_edit`, with config history). No separate DSL. |
| 2026-12-04 | No "show CLI" in the UI. CLI parity comes from one shared protocol, checked by a test. |
| 2026-12-04 | Architecture modelled on silt: pure/shell/wiring crates, a single-owner daemon core with off-core jobs, one event WebSocket, generated TS types, socket activation, ADRs once code exists. |
| 2026-12-04 | UI is React + Vite + TS (not htmx), so the rule engine can run in the browser as WASM. |
| 2026-12-04 | One plugin model: shipped plugins are WASM like everyone else's. A `command` capability exists for CLI-only tools. The plugin host comes in M2, before the fleet (M3). |
| 2026-12-04 | A vocabulary ("The words") is the source for terms in the UI, CLI, docs and code. restic's terms stay internal. |
| 2026-12-04 | Named versions become items: registered first in a namespace (`namespace/item`); each push makes a numbered version; pushing an unregistered item fails. |
| 2026-12-04 | "Plan" stays as the word for a recurring backup to one destination. |
| 2026-12-04 | Rules page: the list and the preview tree side by side; selecting a rule highlights the paths it decides. |
| 2026-12-04 | Overview shows plans as cards, in a grid sorted by needs attention, then running, then next run. |
| 2026-12-04 | Queue: no dragging. Each waiting job shows its position, changed with move up/down and a position menu. |
| 2026-12-04 | Roadmap in `ROADMAP.md`: small milestones, each ending with something usable on the laptop; CLI before UI. |
| 2026-12-04 | No dragging anywhere in the UI. |
| 2026-12-04 | Rules have a name and a priority number; the highest matching priority wins, ties go to exclude. (Superseded below.) |
| 2026-12-04 | A job's priority comes from its plan (or item); it can be changed for one job without changing the plan. |
| 2026-12-04 | Several machines deferred until it has had more thought; build for one machine, keep `HostId` in the protocol. (Superseded below by the family direction.) |
| 2026-12-04 | Notifications go to an inbox first (deduplicated, with inline actions); the phone gets Web Push via the PWA over the tailnet. |
| 2026-12-04 | Rules use list order (last match wins, no priority numbers, no ties), reordered with up/down arrows and a position menu like the queue. No dragging. |
| 2026-12-04 | A rule that matches a folder covers everything inside it. Size and age only match files and symlinks, and `not` never matches a folder. See [ADR 0004](docs/adr/0004-folders-cover-their-contents.md). |
| 2026-12-04 | Rules without an `action` only route; exclude rules can't. Rule tests describe their path rather than reading the disk, and edits that break a passing test aren't saved. |
| 2026-12-04 | A Destinations page lists and configures destinations, in M7; first-run setup reuses its "add a destination" flow. |
| 2026-12-04 | Rules have no `set`: hooks belong to plans and items, retention to plans. restic applies retention to whole snapshots, so per-rule retention couldn't work. See [ADR 0002](docs/adr/0002-rule-engine-semantics.md). |
| 2026-12-05 | The direction widens to a family's devices: see [docs/vision.md](docs/vision.md). No editing the same file on several devices, no private files within one setup (use a separate setup), phones upload through existing apps. |
| 2026-12-05 | Storage goes through `rustic_core` as a library; the walk is the only filter and rustic backs up its exact list. Repositories stay restic-format and are tested with `restic check`. See [ADR 0005](docs/adr/0005-storage-through-rustic.md). |
| 2026-12-05 | Catalog, device status and settings are shared as SQLite session records: immutable, signed, encrypted files in each repository's `sietch/` folder, applied by every device to its own copy. See [ADR 0006](docs/adr/0006-shared-state-as-sqlite-records.md) and [docs/shared-state.md](docs/shared-state.md). |
| 2026-12-05 | No heartbeat records: every scheduled run writes a record, so the last run is also "last seen". |
| 2026-12-05 | Computers first; phones move to Later. |
| 2026-12-05 | A plan still backs up one device to one destination; several destinations mean several plans. Every destination of a setup shares chunker parameters, so content hashes compare across destinations and snapshots can be copied. |
| 2026-12-05 | Roadmap re-cut for the family direction: first backup (rustic), daemon, catalog, several computers, getting things back, receiving, safety, UI, items. Google Drive, the live link, the gateway, plugins, phones and photo ingest come later. |
| 2026-12-05 | Linux first, then macOS and Windows; portable paths above the OS, case as a property of the device. See [ADR 0007](docs/adr/0007-linux-first-then-macos-and-windows.md). |
| 2026-12-05 | Remote storage providers are WASM storage plugins, like password managers; local folders are built in (amended below: `local` is a plugin too). B2 and Google Drive wait until the plugin host (M11); until then, destinations are disks and network shares. See [ADR 0008](docs/adr/0008-storage-providers-as-plugins.md). |
| 2026-12-06 | Local folders don't protect against ransomware, and sietch accepts that. |
| 2026-12-06 | Every destination is a storage plugin (`plugin = "local"` + `path`); `local` is shipped and native until the plugin host lands. See [ADR 0008](docs/adr/0008-storage-providers-as-plugins.md). |
| 2026-12-06 | Every milestone ends with automated end-to-end tests that run in CI (several devices simulated with separate homes sharing a destination folder), so progress doesn't wait on manual testing. M1 is done. |
| 2026-12-06 | A new destination copies its chunker parameters from the first destination that holds a repository; `local` folders are only created where their parent exists. |
| 2026-12-06 | M2 is done. M3: the daemon owns the queue and plans' history in `local.db`; every CLI command but the rule tools goes through it; jobs run in `sietch worker` processes that cancel by being killed. See [ADR 0009](docs/adr/0009-the-daemon-and-its-workers.md). |
| 2026-12-06 | Schedules: intervals counted from the last run's start, or a local time of day or week; a plan that never ran is due at once; missed runs catch up once; failures back off from 15 minutes to 4 hours. Conditions that can't be read never make a plan wait. |
| 2026-12-06 | `run`, `cleanup` and `restore` queue a job and return; `--wait` follows it with the same output and exit codes as before. |
| 2026-12-06 | Tests inject the daemon's clock, conditions and read speed through `SIETCH_TEST_*` variables; the M3 end-to-end test drives the real binaries with them. |
| 2026-12-06 | M3 is done. M4: plan history moves to `shared.db`, so status survives a rebuild. A device is named by `[device] id` or its hostname and signs records with an Ed25519 key in its config folder (the one secret on disk); other devices trust its published key the first time they see it, until M5's member list. Records are XChaCha20-Poly1305 with a key derived from the repository master key, checkpointed every 20. Jobs wait until a device has read its own records; one with none in any reachable destination is new. See [ADR 0010](docs/adr/0010-records-keys-and-sync.md). |
| 2026-12-07 | M4 is done. M5: the first device to invite another becomes the administrator; only its member list says whose records count, with which key; a device not on it is ignored, and a removed device's later records don't count. An invite carries secret references, never passwords, plus the administrator's key and a one-time secret for the join proof. Settings are records: each device publishes its config files, and each file's newest edit by the device or the administrator holds. Stale devices (two days unseen) and plans (a day past due) show everywhere. Cleanup works per device and, once there is an administrator, only there. See [ADR 0011](docs/adr/0011-joining-members-and-settings.md). (Superseded below: no administrator.) |
| 2026-12-07 | M5 reworked before merging: no administrator or member list. Each device has its own repository in each destination, which only it writes, with a password derived from its device key; paired devices get a read key sealed to their encryption key. Trust follows the devices' peer lists; any trusted device can remove a lost one, which deletes its read keys. Settings are read-only on other devices; each device cleans up its own repository. See [ADR 0011](docs/adr/0011-devices-and-read-keys.md). |
| 2026-12-07 | Google Drive moves up to M6, built in through rustic's OpenDAL backend and becoming a plugin with the plugin host. |
| 2026-12-07 | M5 is done. M6: Google Drive goes through sietch's own Drive v3 client in `sietch-repo` instead of OpenDAL, so it can resume uploads, retry rate limits, trash instead of delete and be tested against a fake Drive server. The user brings their own OAuth client with only `drive.file`; the refresh token is printed by `sietch dest sign-in`, never stored by sietch. Drive repositories use 128 MiB packs. See [ADR 0012](docs/adr/0012-google-drive.md). |
| 2026-12-07 | M6 is done. The UI moves ahead: M10 (status), then M7, M11 (rules), M8 and M9 each with their screens. The daemon serves the UI on `127.0.0.1:7457`; `sietch ui` signs a browser in with a one-time link that sets a cookie derived from the device key, and Host and Origin are checked. One `POST /api/request` route takes the socket's envelope; `/api/events` sends every change to every tab, with no topics. A missing `sietch.toml` is an empty config, so a new computer is set up from the UI (`plans add`, `inbox` and `ui` are new commands). The UI is tested with Playwright against the real binary. See [ADR 0013](docs/adr/0013-web-ui-api-and-sign-in.md). |
| 2026-12-07 | M10 is done. M7: runs are the unit of time for browsing (`ls --run`); compare takes two runs of one plan and calls a file changed when its catalog version is different; `dump` and `/api/download` stream a file, or a folder as zip or tar, without staging, and a download is allowed by `Sec-Fetch-Site` instead of `Origin`; `restore --in-place` needs paths and `--yes` or a prompt. See [ADR 0014](docs/adr/0014-getting-things-back.md). |
| 2026-12-07 | M7 is done. M11: the rule engine runs in the browser as WebAssembly (`sietch-wasm`, three exports, JSON in and out); `preview` and `explain` take staged config files; a save that makes a passing rule test fail is refused; config history is `.history/<n>.json` with each file's text from before, not a git repository, and going back is itself a change. See [ADR 0015](docs/adr/0015-rules-in-the-browser.md). |
| 2026-12-08 | M11 is done. M8: receives are `[[receive]]` rules matched against the other device's catalog, starting from one folder that `into` replaces; the daemon keeps them up to date from the other device's backups, so it can be off. A receive never writes over a file it didn't put there: a file in the way, or a copy changed here, is left alone and reported in the inbox, and a changed copy stops being a copy. Copies are read-only, recorded only on this device, and left out of its backups with the folders holding only copies. One-off copies are flat restores. See [ADR 0016](docs/adr/0016-receiving.md). |
| 2026-12-08 | M8 is done. M9: a run that changed or lost at least half its plan's files (and at least 20; `[safety]`) is held, as a shared row in the same record as the run; cleanup keeps every snapshot before an unreleased held run, and only its device releases it. Alerts are shared rows, one per kind and subject, counted and resolved; the inbox is built from them. Each device checks its own repositories weekly; desktop notifications go out on every computer for alerts that are new or came back; plans can ping a healthchecks URL. Records move to schema 3. See [ADR 0017](docs/adr/0017-held-runs-and-alerts.md). |
| 2026-12-10 | The binary reports errors with `er` instead of `exn`: the same tree of causes under a typed top error, with shorter context calls and source locations. Libraries keep `thiserror`; what people see is unchanged. See the amendment to [ADR 0001](docs/adr/0001-one-binary-and-crate-layout.md). |
| 2026-12-10 | sietch is public and licensed AGPL-3.0-or-later: anyone may use, change and share it, and a changed version others use, over the network included, must come with its source. Every dependency is under a permissive licence that allows this. |
| 2026-12-11 | Onboarding and self-onboarding plugins (Linux first): target a technically capable person setting up the household, UI-first with full CLI parity. The native OS credential store (`systemd-creds --user` on Linux) stays native for plugin bootstrap tokens and optional local secrets, while users control where backup secrets live (e.g. everything in 1Password, only its login in the OS store). Both `secret-provider` and `storage` plugins ship embedded Markdown setup guides, prerequisite checks, live health/ref tests, and optional `sign-in`, with host-captured redacted debug logs everywhere. One entry command bootstraps the systemd daemon with confirmation and opens setup; onboarding finishes with a recovery summary. Sietch will not ship its own Google OAuth client; onboarding embeds [docs/google-drive.md](docs/google-drive.md) instead (amending [ADR 0012](docs/adr/0012-google-drive.md)). |
