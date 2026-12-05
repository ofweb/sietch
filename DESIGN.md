# sietch — design

> Status: draft. The rule engine (M1) is built; the rest isn't yet. This
> document is updated as decisions are made; see [Decision log](#decision-log).

sietch backs up files and folders from my machines (laptop now, a NixOS home
lab later) to Google Drive, Backblaze B2 and other providers. It uses
[restic](https://restic.net) for encrypted, deduplicated, versioned snapshots
and [rclone](https://rclone.org) to talk to storage providers. It runs as a
systemd service on each machine, and every machine serves the same small web UI,
reachable over Tailscale.

## The words

These are the terms the UI, the CLI, the docs and the code all use. When a
term changes, it changes here first.

Files reach a destination in two ways: **plans** back up whatever the
**rules** pick, on a schedule; **items** are registered things you **push**
new **versions** of, when you decide.

| Term | Meaning | Example |
|---|---|---|
| **Machine** | A computer running sietch. One for now. | the laptop |
| **Destination** | Where backups are stored. Holds one encrypted restic repository per machine. | Google Drive, Backblaze B2 |
| **Snapshot** | One saved state of some files in a destination. Every restore and download comes from a snapshot. A plan run makes one; a push makes one, and that snapshot *is* the version. | `3e7a55d0` |
| **Rule** | Matches files (glob, regex, size, age, marker file, ...) and includes or excludes them. For included files it says which plans they go to. Rules are in order; the last match wins. | `#6` (`build output`): exclude `re:/(node_modules\|target)/` |
| **Plan** | A recurring backup to one destination: how often (schedule), how long snapshots are kept (retention), and when to wait (conditions). Each run of a plan makes a snapshot. | `drive-hourly`, `b2-nightly` |
| **Namespace** | A group of items, with defaults for them: hooks, destinations, how many versions to keep. | `minecraft` |
| **Item** | A thing you registered and push versions of: one or more paths, optionally with globs to leave out. Belongs to a namespace. | `minecraft/adventure` |
| **Version** | One push of an item. Numbered (v1, v2, ...) by sietch, with an optional label and note. | `minecraft/adventure` v4 "pre-update" |
| **Push** | Saving a new version of an item now, from the UI, the CLI or a script. | `sietch push minecraft/adventure` |
| **Job** | One piece of work: a plan run, a push, a restore, a cleanup or a check. | |
| **Queue** | The jobs running and waiting, in order. | |
| **Priority** | Decides the order of jobs: **urgent** (pushes, restores), then **normal** (plan runs and their cleanups), then **background** (checks). A job gets its priority from its plan (or item), and it can be changed for that one job. Within a priority, jobs run in the order you set. | |
| **Retention** | Which snapshots a plan keeps. A **cleanup** job removes the rest. | 24 hourly, 7 daily, 4 weekly, 12 monthly |
| **Pin** | Marks a snapshot that retention never removes. | |
| **Hook** | A command run before and after a backup or push. | tell Minecraft to save and pause (RCON) |
| **Condition** | When a plan waits instead of running. | on battery, metered network |
| **Stale** | A plan with no successful run for longer than it should have. | |
| **Inbox** | Where sietch tells you what happened, with buttons to act on it. | "b2-nightly failed" |
| **Secret reference** | Where a password lives. sietch never stores the password itself. | `op://sietch/restic-laptop-b2/password` |
| **Restore** | Putting files from a snapshot back on disk: to a new folder, or where they came from. | |
| **Download** | Getting files from a snapshot in the browser: one file, or a folder as a zip. | |
| **Preview** | The rules applied to your files, shown as a tree: each path is *in*, *out*, *partly* in, or *not selected*, with the rule that decided it. | |

restic's own words (`forget`, `prune`, `check`, `tag`, repository) stay
inside sietch's code and logs; the UI says cleanup, check, label and
destination.

## Goals

1. **Status at a glance**: per machine and per plan: last good backup, failures,
   stale plans, what is running.
2. **Restore**: browse snapshots, see the version history of a file, download a
   specific version (a file, or a folder as zip/tar), or restore to a path on any
   machine.
3. **A rule engine drives everything**: which files are backed up (globs,
   regexes, size, age, ...; include then deselect), and *where and how*
   (destination, schedule, retention, priority, hooks).
4. **Named versions on demand**: scripts can say "I just made a new version of
   X" (e.g. `mc-up` → `minecraft/modded2`), optionally pinned so retention never
   removes it.
5. **A queue you can see and change**: reorder, prioritise, cancel and retry.
6. **Several machines, home or away** (deferred, see below): works from anywhere through Tailscale;
   no dependence on being at home.
7. **Secrets in password managers**: 1Password first; more providers as
   plugins.
8. **Plugins**: written in Rust, compiled to WASM, run in a sandbox.
9. **Notifications**: failures, stale backups, and anything that needs me to act.
10. **Photo ingest** (later): mirror iCloud Photos and Google Photos for two
    people. Only I use the UI.

## Non-goals (for now)

- Being a photo gallery. Ingest puts photos in a folder; viewing is another
  tool's job (e.g. Immich).
- Windows or macOS agents.
- Several UI users or roles. One admin (me); other people only own ingest
  accounts.
- Backing up live databases directly. Use hooks to dump or quiesce first.

## Current situation

- **Laptop** (CachyOS/Arch): the first and, for now, only machine.
- **Home lab**: down for migration to NixOS. When it's back it gets a NixOS
  module and may become the storage gateway (see below).
- **Existing backups**: the only thing in B2 today is phone apps backing up
  photos. sietch starts fresh, with its **own bucket(s)**, and never touches
  the phone-app buckets. Later, photo ingest may read from them (see
  [Photo ingest](#photo-ingest-later)).
- **Password manager**: 1Password.
- **Network**: Tailscale tailnet.

---

## Architecture

```
            browser (any machine on the tailnet, or localhost)
                 │  https://<host>.<tailnet>.ts.net   (tailscale serve)
                 ▼
 ┌──────────── sietchd (laptop) ─────────────┐        ┌──── sietchd (homelab) ────┐
 │ UI + API ◄──── peer API over tailnet ─────┼───────►│ UI + API                  │
 │ rule engine → planner → queue → runner    │        │ ... same ...              │
 │ scheduler · hooks · notifier · index      │        │ [gateway role, optional]  │
 │ plugin host (wasmtime)                    │        │  append-only restic REST  │
 │ secrets (1Password, ...)                  │        │  maintenance (prune/check)│
 └──────┬─────────────────────────────▲──────┘        └────────────┬──────────────┘
        │ restic → rclone (direct)    │ unix socket                │ rclone
        ▼                             │                            ▼
  Google Drive · B2 · ...      sietch CLI / mc-up            Google Drive · B2
```

One binary, `sietch`:

| Command | What it is |
|---|---|
| `sietch daemon` | Runs on every machine (systemd). Scheduler, queue, rule engine, runner, file index, notifications, plugin host, API and **UI**. |
| `sietch daemon --gateway` | Also acts as the storage gateway (later, home lab). |
| `sietch <cmd>` | CLI: `status`, `push`, `queue`, `explain`, `restore`, ... Talks to the local daemon over a unix socket. |

### Interfaces: UI first, CLI for everything

I'll mostly use the **UI**, but **everything the UI can do, the CLI can do
too**.

- **One protocol**: `sietch-proto` defines a typed `Request`/`Response` enum,
  plus the views and events. The CLI sends it over the unix socket; the web
  UI uses the same types over HTTP. The UI has no private logic, so the CLI is
  never missing anything.
- **CLI parity is enforced**: every `Request` variant has a CLI command, and a
  test checks this. The CLI reference (`docs/reference/cli.md`) is generated
  and also checked by a test.
- **Machine-readable output**: `--json` on every CLI command; `--host <name>`
  targets a peer through the local daemon.
- Rough CLI shape:
  - `sietch status`, `sietch queue [ls|move|prio|cancel|retry|pause]`
  - `sietch push`, `sietch run <plan>`
  - `sietch rules [ls|add|edit|mv|rm|explain|preview|test]`
  - `sietch plans ...`, `sietch dest ...`
  - `sietch snapshots ...`, `sietch history <path>`, `sietch restore ...`,
    `sietch dump ...`
  - `sietch secrets check`, `sietch notify test`
  - `sietch plugins ...`, `sietch peers ...`, `sietch config [diff|history|revert]`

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
| `sietch-types` | pure | Ids and newtypes: `HostId`, `PlanId`, `JobId`, `SnapshotId`, `SecretRef`, `RepoUrl`, `ByteSize`, ... |
| `sietch-config` | pure | Config schema, validation, and edits through `toml_edit` that keep comments |
| `sietch-rules` | pure | The rule engine: parse, evaluate on file metadata, explain, preview. **Also built for the browser**, so the rule editor previews changes instantly. |
| `sietch-sched` | pure | Schedules, conditions, catch-up, retention → `forget` flags, and queue ordering as a state machine (`Queue::push/move/next/...`) |
| `sietch-proto` | pure | `Request`/`Response`, views, bus events, `PROTOCOL` version |
| `sietch-plugin` | pure | Plugin manifests, capabilities, grants |
| `sietch-plugin-api` | SDK | WIT world `sietch:plugin@1` and the Rust SDK for plugins (`wasm32-wasip2`) |
| `sietch-store` | shell | SQLite: `shared.db` (records in and out, [ADR 0006](docs/adr/0006-shared-state-as-sqlite-records.md)) and `local.db` (jobs, queue, caches), and their migrations |
| `sietch-walk` | shell | Parallel filesystem walk feeding `sietch-rules`, pruning subtrees as it goes |
| `sietch-repo` | shell | Owns `rustic_core`: backup from the walk's list, list, read, restore, cleanup, check; progress and cancel ([ADR 0005](docs/adr/0005-storage-through-rustic.md)) |
| `sietch-secrets` | shell | Resolves secret refs (1Password first), in-memory TTL cache |
| `sietch-os` | shell | D-Bus (power, metered, sleep inhibit, desktop notifications), systemd notify/credentials, Tailscale LocalAPI. The only crate where platform-specific code goes. |
| `sietch-plugin-host` | shell | wasmtime host, granting only what each plugin was given |
| `sietch-web` | wiring | The embedded web UI (`web/dist`) |
| `sietch-daemon` | wiring | Core, API, bus, peers, notifications |
| `sietch-cli` | wiring | The `sietch` binary: CLI + daemon |

**The daemon core is a single owner.** One `Core` task owns the state: the
queue, running jobs and plan status. Everything reaches it as an `Event`:
API requests, timer ticks, job progress, peer updates, a finished walk. Long
work (restic runs, walks, index updates) runs **off the core** and sends its
result back as an event. Read-only "view" requests go in their own priority
queue, so the UI stays fast while a backup runs. There are no locks around the
queue, and its rules live in `sietch-sched` and are tested there.

**The daemon starts on demand.** A `sietch.socket` systemd unit (socket
activation) means `sietch push --wait` from a script starts the daemon if it
isn't running. Jobs live in the store, so a restart picks up the queue where
it left off.

**Live updates use one WebSocket per browser tab.** At `GET /api/events` the
browser subscribes to topics (`status`, `queue`, `jobs:<id>`, `rules`,
`inbox`, `peers`). Events **say what changed**, and the browser re-fetches.
The exception is small, frequent ones like job progress, which carry their
data. After a `lagged` event, the browser re-fetches everything. Commands stay
plain HTTP routes.

**Types are generated, not copied.** `web/src/api.generated.ts` is generated
from `sietch-proto`, and a test fails when it's out of date.

**Engineering conventions:**
- `thiserror` in libraries, `exn` in binaries; newtypes; `#[expect]` over
  `#[allow]`.
- `unsafe` is denied everywhere.
- Conventional Commits; changelog entries as files in `changes/`.
- One `scripts/gate.sh` (fmt, clippy, tests, the wasm build of the pure
  crates, generated-file checks), run by CI on every PR.
- Tests run **real restic and rclone** against a local repository and
  rclone's `:memory:`/`local` remotes. Failures are injected with a fake
  rclone remote. Tests with several machines use a separate `SIETCH_HOME` per
  machine.
- Once code exists, this file is split into `docs/architecture.md` (how it's
  built) and **ADRs** in `docs/adr/` for significant decisions. The decision
  log below becomes their index.

### Several machines (deferred: needs more thought)

> **Deferred.** Running sietch across several machines is postponed until it
> has had more thought. Until then, sietch is designed and built for **one
> machine**. The notes below are a starting point, not decisions. What *is*
> kept now: ids and the protocol carry a `HostId`, so adding machines later
> doesn't mean changing the wire format.


Every daemon serves the full UI. The UI shows **the whole fleet**: the local
daemon finds peers on the tailnet (machines tagged `tag:sietch`, via the
tailscaled LocalAPI) and asks for their status over their API. Peers that are
offline are shown with their last known state.

- **Gathering status**: the local daemon polls each peer's status listing
  every few seconds while a UI is open, and right after it passes a command
  on. It doesn't subscribe to every peer's event socket.
- **"All machines" or one machine**: the default view merges every machine's
  plans, queue and inbox into one list, each item marked with its machine's
  colour. Picking a machine filters to it. Acting on an item sends the command
  to its machine.
- **Mixed versions**: peers may run different builds. The client reads the
  fields it knows and ignores the rest, and a missing field reads as absent.
  A change to the wire format bumps `PROTOCOL`.

- Nothing depends on the home lab being up, and being away from home is fine:
  Tailscale connects the machines from anywhere.
- Each machine's state (queue, history, index) lives on that machine. The UI
  can act on any machine: reorder its queue, restore onto it, and so on.

### Access and auth

- The API and UI listen on `127.0.0.1` and a unix socket. Tailnet exposure
  goes through **`tailscale serve`** (HTTPS with a real certificate, at
  `https://<host>.<tailnet>.ts.net`).
- **Authorisation uses Tailscale identity**: the daemon asks tailscaled who is
  calling (LocalAPI `whois`) and checks it against an allow-list (my tailnet
  user for the UI, `tag:sietch` for peer-to-peer calls). No passwords to
  manage.
- The CLI uses the local unix socket (file permissions = auth).

### Storage: direct mode now, gateway later

- **Direct mode (M0)**: the daemon runs restic with an rclone backend straight
  to Drive and B2. This works anywhere with internet.
- **Gateway mode (later)**: the home lab runs an append-only restic REST
  server (`rclone serve restic --append-only --private-repos` or built in).
  Machines push through it over the tailnet, so a compromised laptop can't
  delete backups and only the gateway holds the provider credentials. Per-host
  policy when the gateway can't be reached: `wait` (queue until it is back) or
  `direct` (fall back).
- **Append-only without the gateway, on B2**: give the laptop a B2 application
  key **without the `deleteFiles` capability**, plus a bucket lifecycle rule
  that keeps hidden versions for N days. Deletes become "hide", which can be
  undone. Google Drive has no equivalent, so Drive copies are only as safe as
  the laptop.
- Both modes point at the **same underlying repository**, so switching between
  them doesn't need a migration.

### Maintenance ownership

`forget`, `prune` and `check` need exclusive repository locks. Each repository
has one **maintainer**: the owning machine in direct mode, the gateway when
there is one. This avoids two machines pruning at once.

### Being away from home

- Conditions on plans: `ac_power`, `metered` (NetworkManager's metered flag
  over D-Bus), `on_network` (SSID / tailnet reachability), time windows.
- Bandwidth limits per destination and per network (e.g. tight on a phone
  hotspot, unlimited at home).
- Catch-up: if a run is missed (asleep, offline, conditions not met), it runs
  as soon as conditions allow. Long gaps raise a "stale" notification.
- `systemd-inhibit` stops the machine sleeping while a backup runs (lid close
  is configurable).

---

## Domain model

```
Rule* ──picks──> files ──routed to──> Plan ──runs──> Job ──> Snapshot ──in──> Destination
Namespace ──< Item ──push──> Job ──> Version (= Snapshot) ──in──> Destination(s)
Snapshot ──< FileVersion (index)
```

See [The words](#the-words) for what each term means to a user; this section
is how they're modelled.

- **Destination**: *where*. A restic repository (`rclone:drive:sietch/laptop`,
  `rclone:b2:bucket/laptop`, later `rest:gateway/...`) or a plain rclone mirror
  target.
- **Plan**: *how*. Destination + schedule + retention + conditions + job
  priority + hooks + bandwidth.
- **Rule**: matches files; includes/excludes them and routes them to plans.
- **Namespace / Item / Version**: see [Items](#items-namespaces-and-versions-i-just-made-a-new-version-of-a-thing).
- **Job**: a unit of work in the queue. Kinds in the UI: plan run, push,
  restore, download, cleanup (restic `forget` + `prune`), check; later mirror
  and ingest.
- **Snapshot**: a restic snapshot plus sietch metadata: plan, optional
  **label** and **note**, **pinned** flag, trigger (`schedule` / `manual` /
  `api`).
- **FileVersion**: index row path → (snapshot, mtime, size, change kind).
  Powers file history.

```toml
[destination.drive]
repo     = "rclone:drive:sietch/laptop"
password = "op://sietch/restic-laptop-drive/password"

[destination.b2]
repo     = "rclone:b2:my-bucket/laptop"
password = "op://sietch/restic-laptop-b2/password"
bwlimit  = { default = "0", metered = "500k" }

[plan.drive-hourly]
destination = "drive"
schedule    = "hourly"
retention   = { hourly = 24, daily = 7, weekly = 4, monthly = 12 }
when        = { metered = false }
priority    = "normal"                 # default; jobs from this plan start here

[plan.b2-nightly]
destination = "b2"
schedule    = "daily 03:00"
retention   = { daily = 14, weekly = 8, monthly = 24, yearly = 5 }
when        = { ac_power = true, metered = false }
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
to     = ["drive-hourly", "b2-nightly"]

[[rule]]
name   = "pictures"
match  = "glob:~/Pictures/**/*.{jpg,jpeg,heic,raw,cr3}"
action = "include"
to     = ["b2-nightly"]                    # big stuff only to B2

[[rule]]
name   = "minecraft worlds"
match  = "glob:~/mc-server/instances/*/**"
action = "include"
to     = ["drive-hourly", "b2-nightly"]     # the save-and-pause hook is on the item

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
to     = ["drive-hourly", "b2-nightly"]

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

CLI equivalents: `sietch rules ls|add|edit|mv|enable|disable|rm`, `sietch
explain <path>`, `sietch preview [--plan p] [path]`, `sietch rules test`.
Rules move only within the file they're written in (`sietch.toml` or a
`conf.d/` file); their positions count across all files, in file order.

### Compiling rules to restic

> **Superseded by [ADR 0005](docs/adr/0005-storage-through-rustic.md).** sietch
> hands rustic the exact list of files the walk selected, so nothing is
> compiled to restic arguments. The text below is kept for history.

restic can't decide per file, so for each plan sietch walks the roots in
parallel, evaluates the rules, and compiles the result into:

- **Targets**: the few root directories/files (this keeps restic's snapshot
  `paths` short and stable, so parent snapshot lookup works).
- **An exclude file**: literal, escaped paths of the excluded subtrees,
  collapsed to the highest-level excluded directory.
- **Native restic excludes** for rules that can be expressed in restic (globs,
  `--exclude-larger-than`, `--exclude-if-present`). These are a safety net for
  files created between the walk and the backup.
- **`--parent <last snapshot of this plan>`**, set explicitly.

Known gap: a file created between the walk and the backup that only a
regex/age rule would exclude can slip in. That's acceptable; the next run's
`forget` doesn't remove it, but `explain` shows why.

---

## Items, namespaces and versions ("I just made a new version of a thing")

Things you want explicit versions of (a Minecraft world, a board's production
files) are **registered first** as an **item** in a **namespace**. After that,
each **push** of the item makes a new **version**.

```toml
[namespace.minecraft]
hooks       = ["minecraft-rcon"]
to          = ["drive", "b2"]          # destinations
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
  `sietch:version=4`. Labels, notes and the version counter are in sietch's
  store, and are also written as tags so a destination alone can be restored
  from.
- A push is an **urgent** job. `--wait` returns once the version is uploaded
  everywhere and exits non-zero on failure, so `mc-up` can do
  `sietch push ... --wait && next-step`.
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

## Queue

- One queue per machine (jobs run where the data is). The UI shows them all
  together.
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
- Concurrency: by default one restic job per repository at a time, with a
  configurable global limit.
- Operations: move up/down, run next in its priority, move to the end, cancel (SIGINT so
  restic shuts down cleanly; uploaded data is reused next time), retry, pause
  or resume the queue.
- Coalescing: a new trigger for a plan that is already queued doesn't add a
  duplicate.
- Pipelines: jobs can have follow-ups (plan run → cleanup; later ingest →
  plan run → mirror).

---

## Restore and download

> **Changing.** With [ADR 0005](docs/adr/0005-storage-through-rustic.md) and
> [ADR 0006](docs/adr/0006-shared-state-as-sqlite-records.md), browsing and file
> history read the shared catalog ([docs/shared-state.md](docs/shared-state.md))
> and rustic in-process, not `restic` subprocesses.

- **Browse**: machine → plan/destination → snapshot → tree (`restic ls
  --json`, cached).
- **File history**: the timeline of versions of one path, from the local
  index. The index is built incrementally with `restic diff --json <parent>
  <new>` after each backup.
- **Download**: one file → `restic dump`, streamed to the browser.
  Folder → `restic dump --archive zip|tar`. Nothing is staged on disk.
- **Restore to path**: on any machine. By default it restores to a new
  directory; overwriting in place needs explicit confirmation. Restores are
  `urgent` jobs.

---

## Secrets

Config only holds **secret references**. They are resolved at job time, kept
in memory only (with a short TTL cache to respect provider rate limits), and
passed to restic/rclone via `--password-command`, env vars, or stdin. They
are never written to disk.

```
op://vault/item/field        1Password            (built in, first)
env://VAR · file:///path     escape hatches       (built in)
systemd-creds://name         systemd credential   (built in)
<scheme>://...               anything else        (plugin)
```

### 1Password

- A dedicated **`sietch` vault** and a **1Password service account** with
  read access to that vault only. This works headless at 3 a.m.; desktop-app
  unlock doesn't.
- The service account token is the one bootstrap secret. It is stored with
  `systemd-creds encrypt` (TPM-bound where available) and loaded through
  `LoadCredentialEncrypted=` / `ImportCredential=` in the unit.
- Implementation: `op read` with `OP_SERVICE_ACCOUNT_TOKEN`. Later, possibly the
  1Password SDK.
- Setup wizard: generate repository passwords and **write them into the vault**
  (`op item create`). Then the recovery kit is simply "it's in 1Password,
  vault `sietch`" plus a printable copy of the repository locations.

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
  kinds, settings (a JSON Schema subset, with `secret` fields), and
  capabilities, each with a reason shown when you install it.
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
| `log`, `kv` | Logging and per-plugin state; always available. |

Pure, native parts stay native: the `env://`, `file://` and `systemd-creds://`
secret refs, and desktop notifications over D-Bus.

**Until the plugin host lands (M2)**, 1Password and ntfy are compiled in behind
the same Rust interface the WASM adapter implements. In M2 they move into
shipped plugins, without config changes.

---

## Notifications

Events → **inbox** → routing rules → channels.

- **An inbox in the UI** is where everything lands first: one item per
  (kind, subject). A new event of the same kind for the same plan **updates
  the unread item instead of adding another**. Items carry **inline
  actions**: retry a job, open the log, enter an iCloud 2FA code, unlock
  secrets. A `recovered` event marks the item resolved.
- **Per kind**: show only in the inbox, or also notify. Failures, `stale`,
  `needs_auth` and `secret.unavailable` notify by default.
- **Events**:
  - `job.failed`, `job.succeeded` (opt-in), `plan.stale` (no success in N ×
    the interval)
  - `secret.unavailable`, `ingest.needs_auth` (e.g. an iCloud 2FA code)
  - `repo.check_failed`, `quota.low`, `peer.offline`
- **Channels**:
  - Desktop notifications (freedesktop D-Bus) on the machine where it
    happened.
  - **The phone as a PWA with Web Push**: the UI is installable from
    `https://<host>.<tailnet>.ts.net` (service workers need HTTPS, which
    `tailscale serve` provides). The daemon has its own VAPID key and pushes
    through the phone's push service, so no extra app is needed. Inline
    actions work from the phone too.
  - Plugins: ntfy (shipped), email/SMTP, Pushover, Gotify, Matrix,
    Discord/Slack webhooks.
- **Routing**: match on event, severity, machine or plan → channels.
  Includes a dedupe window, "recovered" follow-ups, quiet hours, and an
  optional daily digest.
- **Dead-man's switch**: a machine can't report that it's been off. Every plan
  can ping a **healthchecks.io**-style URL after each success, so silence
  raises an alert from outside the fleet. Peers also flag each other as
  `peer.offline` / `plan.stale`.

---

## Destinations and mirroring

Two kinds of destination:

1. **Backup (restic repository)**: encrypted, deduplicated, versioned. This is
   the default.
2. **Mirror (rclone sync/copy)**: plain browsable files on the provider,
   optionally wrapped in rclone `crypt`, with `--backup-dir` so deletions are
   kept for a while.

Getting the same data to several restic destinations:

| Approach | When |
|---|---|
| A separate plan per destination | Default. Independent repositories, so one corrupt repository doesn't affect the other. |
| `restic copy` primary → secondary | The source isn't available any more, or to avoid reading local disks twice. Needs `init --copy-chunker-params`. |
| rclone sync of the raw repository | Cheapest, but copies corruption and deletions; only with `--backup-dir`. |

Provider notes:
- **Google Drive**: use our own OAuth client ID (rclone's shared one is
  heavily rate-limited), the `drive.file` scope, ~16 MiB+ pack size, and a
  750 GB/day upload cap.
- **B2**: a scoped application key per machine without `deleteFiles`, plus a
  lifecycle rule keeping hidden versions (see append-only above).

### Destinations in the UI

A Destinations page lists and configures destinations (M7). First-run setup
uses the same "add a destination" flow.

- **List**: a card per destination with the provider, where the repository
  lives, whether it's reachable and its last check, space used, the plans and
  namespaces that use it, and whether its password reference can be read.
- **Add**: pick a provider (Drive, B2), set up the rclone remote (Drive with
  our own OAuth client ID; B2 with a scoped key without `deleteFiles`), create
  the repository, generate its password into 1Password, and show the recovery
  kit.
- **Edit**: name and bandwidth limits, written through `toml_edit` and config
  history like rules.
- **Actions**: check now, remove a stale lock, and remove the destination,
  which is refused while a plan or namespace uses it.
- CLI equivalents: `sietch dest ls|add|init|check|rm`.

---

## Photo ingest (later)

An **ingest** job pulls media from a cloud photo service into a local folder,
which the rules then route like any other files. Each ingest account belongs
to a **person** (me, my wife). Only I use the UI.

| Service | Mechanism | Caveats |
|---|---|---|
| iCloud Photos | [`icloudpd`](https://github.com/icloud-photos-downloader/icloud_photos_downloader) | Needs a 2FA re-auth about every 2 months → `ingest.needs_auth` notification and a code prompt in the UI. Needs "Access iCloud Data on the Web" turned on. |
| Google Photos | Scheduled **Google Takeout** export to Drive, which sietch downloads, unpacks and dedups | Since March 2025 the Photos Library API only exposes media the app created itself, so rclone `googlephotos` can't mirror a library. |

---

## Tech stack

- **Rust** (edition 2024):
  - tokio, axum (HTTP and WebSocket), sqlx/SQLite, serde + toml/toml_edit,
    tracing → journald.
  - `globset` and `regex` for rules, `ignore`/`jwalk` for parallel walks.
  - `wasmtime` (component model) for plugins, `zbus` for D-Bus (desktop
    notifications, NetworkManager, logind).
- **UI**: **React + Vite + TypeScript**, as in silt.
  - TanStack Query for data; invalidated by the `/api/events` WebSocket.
  - `sietch-rules` compiled to WASM for instant rule previews in the editor.
  - Embedded in the binary from `web/dist`; `sietch-web`'s `build.rs` builds
    it when missing. Needs Node 22 + pnpm to build.
  - A PWA manifest + service worker for the phone.
  - UI work starts with mockups (empty, loading, error and full states; light
    and dark; phone width).
- **restic and rclone**: run as subprocesses; `--json` output is parsed into
  typed events. Minimum versions are checked at startup.
- **systemd**:
  - Laptop: a user unit with lingering enabled. Servers: a system unit.
  - `sietch.socket` (socket activation) + `sietch.service` with
    `Type=notify` and a watchdog, ordered after `network-online.target`.
- **Config**:
  - The files are `~/.config/sietch/sietch.toml` + `conf.d/*.toml`, and they
    are the source of truth.
  - The UI and CLI edit them through the API with `toml_edit`, so comments
    and formatting survive hand edits.
  - Every change is validated (rule tests included) before it's written, and
    recorded in **config history** (the config dir is a local git repo that
    sietch commits to). `sietch config history|diff|revert` / UI "undo".
  - sietch **backs up its own config** with every plan, so a new machine can
    be restored from it.
- **Nix**: `flake.nix` with the package, a NixOS module and a home-manager
  module, so the home lab can declare its config in Nix (the UI then shows
  Nix-managed config read-only).

## Milestones

See [ROADMAP.md](ROADMAP.md).

## Open questions

- Overview with many plans: is a three-column grid of cards enough, or a table
  past some number?
- Other providers beyond Drive and B2?
- Drive sign-in from the Destinations page: rclone's OAuth flow redirects to
  `localhost`, which works on the laptop but not from the phone over
  Tailscale. Laptop-only, or our own redirect?
- Photo ingest: should the phone-app photo buckets in B2 be an ingest
  source (read-only), and which apps write them?

## Decision log

| Date | Decision |
|---|---|
| 2026-12-04 | restic + rclone as the engine; Rust; one binary. |
| 2026-12-04 | No central server: every machine serves the UI and finds peers over Tailscale. Auth = Tailscale identity. |
| 2026-12-04 | Start laptop-only in direct mode (home lab is being migrated to NixOS). Gateway later. |
| 2026-12-04 | A rule engine drives selection *and* routing to plans. (Ordering superseded below.) |
| 2026-12-04 | Secrets: 1Password service account first; the bootstrap token in systemd-creds. |
| 2026-12-04 | Plugins: WASM components (wasmtime, WIT); built-ins are native and implement the same traits. |
| 2026-12-04 | Destinations: Google Drive + B2. |
| 2026-12-04 | A single admin uses the UI; other people only own ingest accounts. |
| 2026-12-04 | B2 today only holds phone-app photo backups. sietch starts fresh in its own bucket(s) and never writes to those. |
| 2026-12-04 | The UI is the main interface; the rules page (list, editor, preview tree, explain) is its centre. |
| 2026-12-04 | API first; the CLI covers 100% of the API (enforced by a test); UI actions show their CLI equivalent. |
| 2026-12-04 | Rules are stored as TOML and edited through the UI/CLI (`toml_edit`, config history in git). No separate DSL. |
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
| 2026-12-04 | Several machines deferred until it has had more thought; build for one machine, keep `HostId` in the protocol. |
| 2026-12-04 | Notifications go to an inbox first (deduplicated, with inline actions); the phone gets Web Push via the PWA over the tailnet. |
| 2026-12-04 | Rules use list order (last match wins, no priority numbers, no ties), reordered with up/down arrows and a position menu like the queue. No dragging. |
| 2026-12-04 | A rule that matches a folder covers everything inside it. Size and age only match files and symlinks, and `not` never matches a folder. See [ADR 0004](docs/adr/0004-folders-cover-their-contents.md). |
| 2026-12-04 | Rules without an `action` only route; exclude rules can't. Rule tests describe their path rather than reading the disk, and edits that break a passing test aren't saved. |
| 2026-12-04 | A Destinations page lists and configures destinations, in M7; first-run setup reuses its "add a destination" flow. |
| 2026-12-04 | Rules have no `set`: hooks belong to plans and items, retention to plans. restic applies retention to whole snapshots, so per-rule retention couldn't work. See [ADR 0002](docs/adr/0002-rule-engine-semantics.md). |
| 2026-12-05 | The direction widens to a family's devices: see [docs/vision.md](docs/vision.md). No editing the same file on several devices, no private files within one setup (use a separate setup), phones upload through existing apps. |
| 2026-12-05 | Storage goes through `rustic_core` as a library; the walk is the only filter and rustic backs up its exact list. Repositories stay restic-format and are tested with `restic check`. See [ADR 0005](docs/adr/0005-storage-through-rustic.md). |
| 2026-12-05 | Catalog, device status and settings are shared as SQLite session records: immutable, signed, encrypted files in each repository's `sietch/` folder, applied by every device to its own copy. See [ADR 0006](docs/adr/0006-shared-state-as-sqlite-records.md) and [docs/shared-state.md](docs/shared-state.md). |
