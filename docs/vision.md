# Vision

Why sietch exists and what it should do. How it works is in
[DESIGN.md](../DESIGN.md), the order it gets built in is in
[ROADMAP.md](../ROADMAP.md), and decisions are recorded in [ADRs](adr/README.md).
When the direction changes, this page changes first.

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
- **Safety**: from a dead disk, a stolen laptop, a locked cloud account, a
  provider that changes its terms, and ransomware.
- **Nobody else has to think about it.** One person sets it up; the others
  just have their files.

## Goals

1. **Every computer is backed up off-site.** Each one chooses what it backs up
   with [rules](rules.md). Backups have versions and keep their history.
2. **See everything from any computer.** A catalog of every device's files
   and versions, and each device's status, readable from any of them, even
   when the others are off.
3. **Files go where they are wanted.** A computer can *receive* copies of
   other devices' files, by rules ("the desktop's `Photos` folder") or by
   picking files and folders once ("copy this folder to the laptop").
4. **Versions you can look into.** Browse a file or folder through time, see
   what changed between two versions, and get any version back.
5. **Safe from ransomware and mistakes.** A device can add to the backups but
   can't destroy them. Mass changes are noticed before they become the only
   copy.
6. **No lock-in.** Storage is ordinary disks and providers (a USB disk, a NAS
   share, and through plugins B2, Google Drive and others) in an open format
   (restic's). Several destinations at once, so losing one loses nothing.
7. **Every family computer.** Linux, macOS and Windows, Linux first.
8. **Works from any single computer.** No server has to be up. The home lab
   helps when it is on but is never required.

## Non-goals

- **Editing the same file on several devices.** sietch isn't a sync tool.
  Every file has one *home* device where it is changed. Copies received on
  other devices are read-only. This removes conflicts by design. (Syncthing,
  Dropbox and Seafile do two-way sync; they can run beside sietch.)
- **Phones, for now.** Computers come first. Later, phones upload through
  existing apps to a computer and view through the web UI; a sietch app may
  come after that.
- **Private files within one setup.** Everyone in a setup can see all of its
  files. Files that must stay separate go in a separate setup with its own
  storage and password.
- **Accounts and roles.** sietch is one person's computers: no logins, no
  administrator. Each computer is its own, and pairing decides which
  computers see each other.
- **A photo gallery.** Viewing photos is another tool's job (e.g. Immich).
- **Live databases.** Dump or stop them first.

## The model

### Computers, people and destinations

A **device** is a computer (later also a phone). Devices **pair** with one
another and share the same **destinations**. Each device has its own restic
repository in each destination, which only it writes, under a password only
it holds; it gives the devices it paired with a read key. A lost computer is
removed from any other: it loses its read keys, and what it writes later
doesn't count.

### Backup: each computer sends its own files

Each computer runs sietch. Its rules pick what it backs up and route it to
**plans**; each plan backs up to one destination on a schedule, and keeps
versions by its retention. Sending the same files to several destinations
means routing them to several plans. A device's backups are the truth for its
files: if it dies, they are restored from them.

### The catalog: everyone's files, from any computer

After each backup a device publishes, next to its snapshots, what it backed
up (every file and version) and how its plans are doing. These **records**
are encrypted and signed. Every computer applies every device's records to
its own copy, so it can show all devices, their files and their status, even
when the others are off.

When computers are online together, Tailscale can link them directly (later):
live progress, commands, and faster copies at home. Nothing depends on it.

### Receiving: copies on other computers

A computer's **receive rules** say what it wants from other devices, in the
same rule language plus the device it comes from. Picking a file or folder
("copy to this computer") is a one-off receive.

Receiving is a **restore from the off-site backup**, so the device the files
come from can be off, lost or broken. Received copies are read-only, are
updated when their home device backs up a new version, and aren't backed up
again as the receiving computer's own files.

### Versions and changes

Every backup is a snapshot, so every file has a history. sietch shows a file
or folder through time and what changed between two versions (added, removed,
changed, and a text diff where it makes sense). Cleanup keeps hourly, daily,
weekly, monthly and yearly versions per plan.

### Ransomware and mistakes

- **Devices only add**, where the storage can enforce it: each device's keys
  can write new data but can't delete or overwrite (B2 keys without
  `deleteFiles` plus a lifecycle rule; later an append-only gateway on the
  home lab). Local disks can't enforce it, so they don't protect against
  ransomware; they protect against dead disks, lost computers and mistakes.
- **Each device cleans up its own backups**, and no other device writes
  there.
- **Mass changes are held.** A backup where a large share of files changed or
  became unreadable is held, and raises an alert, before cleanup can remove
  the versions before it.
- **Several destinations**, so a locked or lost account isn't the only copy.

### Settings

Each computer's settings (rules, plans, receives) are TOML files in its config
folder, tracked in git. Settings are also published as records, so every
other computer shows them, read-only; only the computer itself changes them.

## Where today's code fits

| Today | In this vision |
|---|---|
| Rule engine (`sietch-rules`) | Picks each computer's backups and, with a source device, its receives. |
| Walk and preview (`sietch-walk`, `sietch preview`) | Selects exactly the files each backup gets; preview also shows what a receive would bring. |
| `sietch explain`, rule tests | Unchanged. |
| Plans | Back up a computer's selected files to one destination on a schedule. |
| `HostId` in the protocol | Became the device id (`DeviceId`), named in `[device] id`. |

## Open questions

- **Joining**: what an invite carries, how it reaches the new computer, and how
  a lost computer is cut off.
- **Mass-change detection**: which signals (share of files changed, unreadable
  contents, renamed extensions) and how a held backup is released.
- **Receive conflicts**: what a receive does when its target folder already
  holds a local file.
