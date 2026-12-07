# 0011: Devices, pairing and read keys

- Status: accepted
- Date: 2026-12-07

## Context

M4 ([ADR 0010](0010-records-keys-and-sync.md)) puts every device's
snapshots in one repository per destination, under one password, and
trusts each device's key the first time it sees it. Anyone with that
password can add a device whose records count. A lost or stolen laptop
holds the password to every device's backups, and nothing can take it
away again.

sietch is used by one person with several computers. It has no accounts,
roles or administrator. What it needs:

- Each computer is its own: its own repository, which only it writes, under
  a password only it knows.
- Each computer can read the others' repositories: browse their files and
  status, and restore from them, also while the other is off.
- Pairing a second computer without copying passwords around.
- A lost computer can be removed: it loses what it can still read, and
  what it writes later doesn't count.
- Settings stay on the device they belong to. Another device shows them,
  and never changes them.

## Decision

1. **One repository per device per destination.** In a destination at
   path `P`, device `d`'s restic repository is `P/<d>/`. Records and keys
   are in `P/sietch/<d>/`:
   - `device.pub`: the device's public keys, an Ed25519 key it signs
     records with and an X25519 key that read keys are sealed to;
   - its records, as in ADR 0010;
   - `join`: the join proof, while it is pairing;
   - `readers/<reader>`: the read key it gave each paired device.

   `sietch` isn't a valid device id, so no repository is named like the
   records folder.
2. **Passwords come from the device key.** `device.key` (mode 0600, in the
   config folder) holds a 32-byte seed. The signing key is the seed; the
   encryption key and each repository's password are derived from it with
   HKDF-SHA256. A destination needs no `password` in the config; one that
   names one (`dest add --password`) uses it instead. `sietch dest
   password <dest>` prints the password, for plain `restic` or for
   keeping on paper. Losing `device.key` without that copy loses the
   repository.
3. **Records are encrypted with the owner's repository.** The record key
   is derived from the master key of the repository the records sit next
   to, so a device reading another's records first opens that device's
   repository with the read key it was given.
4. **Pairing.** `sietch invite <device>` writes a TOML file (mode 0600):
   the device id to join as, the inviter's id and both public keys, a
   random 32-byte secret, and the inviter's destinations without
   passwords. `sietch join <file>` writes `[device] id` and the
   destinations into `sietch.toml`, pins the inviter's keys, and publishes
   `sietch/<device>/join`: HMAC-SHA256, keyed by the secret, over
   `"sietch join v2\0" ‖ device ‖ "\0" ‖ signing key ‖ encryption key`.
   The inviter's records pass checks the proof against its pending invite
   in constant time, lists the device as a peer, and forgets the secret.
   The joiner stops publishing the proof once a trusted device lists it.
   A copied `device.pub` without the secret can't pair.
5. **Trust is a walk over peer listings.** Each device lists the devices
   it paired with, and their keys, in its own `peer` rows. A device trusts
   itself, the devices it pinned when joining, and, breadth first, every
   device listed by a device it trusts. The nearest listing decides a
   device's keys. Records of any other device are reported as ignored and
   never applied.
6. **Read keys.** For every trusted device, a device adds a restic key to
   each of its own repositories with a random 32-byte password (the key's
   hostname is the reader, its username `sietch reader`), and seals that
   password to the reader's encryption key in `readers/<reader>`:
   X25519 with an ephemeral key, HKDF-SHA256, XChaCha20-Poly1305, with
   `"sietch read key v1\0" ‖ owner ‖ "\0" ‖ reader` as associated data.
   Only the reader can open it, and only for that owner's repository.
7. **Removing a device** (`sietch devices rm`) marks its peer row removed,
   with the last of its records this device has applied. Any trusted
   device's removal counts everywhere, at the earliest point any of them
   gave; a removed device vouches for nobody, and a device never removes
   itself. At the next pass every device that trusts the removal deletes
   the removed device's restic keys and `readers/` file from its own
   repositories. Its records up to the removal stay, so its backups can
   still be browsed and restored; later ones don't count.
8. **Settings are each device's own.** A device publishes its config files
   (`sietch.toml`, `conf.d/<name>.toml`) as `config_file (device, path,
   edited_at, text)` rows when they change. `sietch config show --device`,
   `sietch rules ls --device` and `sietch status --device` read them;
   nothing writes another device's settings.
9. **Each device cleans up its own repository**, by its own retention, and
   only it writes there, so two devices never prune the same repository.
   `check` (M9) will follow the same rule.
10. **Staleness** is pure (`sietch-sched`): a device is stale when its
    latest record is two days old (a device with nothing to record says
    it's running every six hours); a plan is stale a day past when it was
    due after its last success. Manual plans, and plans that never
    succeeded, are never stale.
11. **Restoring from another device**: `sietch snapshots --device` and
    `sietch restore --device` open that device's repository with its read
    key. `--plan` finds the destination in the plans it published.
12. **Schema 2.** The new tables (`peer`, `config_file`, and the local
    `setup`, `invite`, `pin`) come with a second migration, which also
    drops M4's `device_key`. Records carry schema 2: a sietch from M4
    refuses them until it is updated, as ADR 0006 intends.

## Consequences

- The M5 test pairs two devices through one shared folder and runs the
  scenarios end to end: an unpaired device with its own repository there
  is ignored and given no key; each device shows the other's files,
  status and settings while the other is off, and restores from its
  snapshots; three days later the stopped desk shows as stale; removing
  it deletes its read key, and its later records don't count; plain
  restic checks each repository with its owner's password.
- **A removed device may keep what it already read.** restic has no
  read-only keys: every key unlocks the repository's master key, and the
  master key never changes. A device that was paired can have kept the
  master keys of the repositories it could read, so removing it stops it
  from opening them with its key, not from reading data it could reach
  with a master key it saved. Changing that takes a new repository (a new
  master key) and copying the snapshots over; sietch doesn't do that yet.
  The same holds for writing: the master key also lets a device write, so
  "only the owner writes" holds for sietch, not against a device that
  went rogue while it was paired.
- `device.key` now unlocks the device's own repositories and, through
  the read keys sealed to it, every repository it was given. It stays in
  the config folder, mode 0600, and is never sent anywhere.
- Pairing takes a sync on each side: the joiner publishes its proof, the
  inviter pairs and gives it a key, and the joiner then reads the
  inviter's records.
- Deduplication no longer works across devices: two computers with the
  same files store them twice. Most data differs per computer anyway.
- M4's single repository at the root of a destination isn't read any more.
  M4 was never released, so nothing migrates it.
