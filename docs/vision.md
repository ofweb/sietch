# Vision

> **Status: draft for discussion.** This is where sietch is heading. It widens
> what [DESIGN.md](../DESIGN.md) describes (one laptop, one admin) to a family
> with several computers and phones. Where the two disagree, this page is the
> direction and DESIGN.md is what is designed in detail so far. Settled points
> move into DESIGN.md and an ADR.

## The problem

A family's files are spread over several computers and phones, and over cloud
accounts that can lock them out. What they want:

- **One place to see everything**: every file on every device, and whether each
  device is safe, from any device.
- **Copies on the devices that need them**: a folder from the desktop on the
  laptop, the kids' school work on the family computer. Not everything
  everywhere.
- **History**: older versions of files and folders, and what changed between
  them.
- **Safety**: from a dead disk, a lost phone, a locked cloud account, a
  provider that changes its terms, and ransomware.
- **Nobody else has to think about it.** One person sets it up; the others
  just have their files.

## Goals

1. **Every device is backed up off-site.** Each device chooses what it backs
   up with [rules](rules.md). Backups have versions and keep their history.
2. **See everything from anywhere.** A catalog of every device's files (as of
   its last backup) and each device's status, readable from any device.
3. **Files go where they are wanted.** A device can *receive* files from other
   devices, by rules ("the `Photos` folder from every phone") or by picking
   files and folders once ("copy this folder to the laptop").
4. **Versions you can look into.** Browse a file or folder through time, see
   what changed between two versions, and get any version back.
5. **Safe from ransomware and mistakes.** A device can add to its backups but
   can't destroy them. Mass changes are noticed before they become the only
   copy.
6. **No lock-in.** Storage is ordinary providers (B2, Google Drive, a disk at
   home, anything rclone reaches) in an open format (restic). Several
   destinations at once, so losing one account loses nothing.
7. **Works from any single device.** No server has to be up. The home lab
   helps when it is on but is never required.

## Non-goals

- **Editing the same file on several devices.** sietch isn't a sync tool.
  Every file has one *home* device where it is changed. Copies received on
  other devices are read-only; changing one means it becomes a new file with
  that device as its home. This removes conflicts by design. (Syncthing,
  Dropbox and Seafile already do two-way sync; they can run beside sietch.)
- **Our own phone apps, for now.** Phones use existing apps (below) and the
  web UI. A sietch app may come later.
- **A photo gallery.** Viewing photos is another tool's job (e.g. Immich).
- **Several administrators.** One person administers; everyone else is a
  person whose devices are looked after.
- **Live databases.** Dump or stop them first.
- **Private files within one setup.** Everyone who can use a sietch setup can
  see all of its files. Files that must stay separate go in a separate setup
  with its own storage and password.

## The model

### Devices and people

A **device** is a computer or phone. It belongs to a **person**. All devices
of one setup share one restic repository per destination, so a file on two
laptops is stored once.

### Backup: each device sends its own files

Each computer runs sietch. Its rules (today's rule engine) pick what it backs
up, and to which plans; a plan sends its snapshots to one or more
destinations. A device's backups are the source of truth for its files: if the
device dies, its files are restored from them.

### The catalog: everyone's files, from any device

After each backup a device writes, next to its snapshots in the off-site
storage:

- a **catalog** of what it has (paths, sizes, dates, versions), and
- its **status** (last good backup per plan, errors, free space, last seen).

Both are encrypted like the files. Any device of the setup can read them, so
the UI on any device shows all devices, even ones that are off.

When devices are online at the same time, Tailscale lets them talk directly:
live status, and faster copies over the local network.

### Receiving: copies on other devices

A device's **receive rules** say what it wants from other devices, using the
same rule language with a source device or person. Picking a file or folder in
the UI ("copy to the laptop") adds a one-off receive.

Receiving is a **restore from the off-site snapshot**, not a copy from the
other device, so the source device can be off, lost or broken. If both are
online, a direct copy is a shortcut. Received copies are read-only and are
updated when their home device backs up a new version.

### Versions and changes

Every backup is a snapshot, so every file has a history. The UI shows a file
or folder through time and what changed between two versions (added, removed,
changed, and a text diff where it makes sense). Cleanup keeps hourly, daily,
weekly, monthly and yearly versions per plan.

### Ransomware and mistakes

- **Devices only add.** Each device holds credentials that can write new
  snapshots but can't delete or overwrite old ones (B2 keys without
  `deleteFiles` plus a lifecycle rule; object lock; or the append-only gateway
  when the home lab is on).
- **Cleanup is separate.** Removing old versions needs a separate credential
  held by the administrator, not by every device.
- **Mass changes are flagged.** A backup where a large share of files changed
  or became unreadable (encrypted) is held for review before it can cause old
  versions to be cleaned up, and raises an alert.
- **Several destinations.** Each plan can send to more than one provider, so a
  locked or lost account isn't the only copy.

### Phones

Phones get a reduced feature set:

- **Upload**: existing apps send the phone's photos and chosen folders to a
  computer running sietch when they are near it (Syncthing-Fork on Android,
  Möbius Sync or PhotoSync on iOS). The computer backs them up as the phone's
  files, with the phone as their home device.
- **Viewing**: the web UI (installable as a PWA) shows every device's files,
  status and versions, and can download files.
- **Later**: a sietch app that backs up directly.

### Settings from several devices

Settings (rules, plans, destinations, receives) live in each device's config,
tracked in git as today. Shared settings (people, destinations) are
written to the off-site storage so any device can read them. Only the
administrator changes shared settings; a device changes only its own. That
keeps "works from any device" without needing to merge edits.

## Where today's code fits

| Today | In this vision |
|---|---|
| Rule engine (`sietch-rules`) | Picks each device's backups and, with a source device or person, its receives. |
| Walk and preview (`sietch-walk`, `sietch preview`) | The same on every computer; preview also shows what a receive would bring. |
| `sietch explain`, rule tests | Unchanged. |
| Plans | Send a device's selected files to destinations. |
| `HostId` in the protocol | Becomes the device id. |
| Gateway mode | Optional; append-only credentials work without it. |

## Open questions

- **Catalog format**: decided: SQLite session records
  ([ADR 0006](adr/0006-shared-state-as-sqlite-records.md),
  [shared state](shared-state.md)); storage through rustic
  ([ADR 0005](adr/0005-storage-through-rustic.md)).
- **Joining**: how a new device gets the repository password and storage
  credentials, and how a lost device is cut off.
- **Mass-change detection**: which signals (share of files changed, entropy of
  new contents, renamed extensions) and how a held backup is released.
- **Phone uploads**: which app per platform, and how the receiving computer
  learns which phone the files came from.
- **Receive conflicts**: what happens when a received path already holds a
  local file.
