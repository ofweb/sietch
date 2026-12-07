# 0011: Joining, the member list and settings as records

- Status: accepted
- Date: 2026-12-07

## Context

M4 ([ADR 0010](0010-records-keys-and-sync.md)) lets every device read every
other device's records, trusting each device's key the first time it sees
it. Anyone with a destination's password can then add a device whose
records count, and nothing says which devices belong to a setup. M5 adds:

- Joining a second computer without copying files around by hand.
- A member list that decides whose records count and which key each
  signs with, and removing a device from it.
- Settings that one device can change for another, even while that
  device is off, and that end the same on both when edited twice.
- Status for every device, and noticing devices and plans that stopped.
- Cleanup and check on one device, so two devices never prune the same
  repository at once.

## Decision

1. **The administrator** is the first device that invites another. It
   writes a `member` row for itself (role `administrator`) and for every
   device it already reads records from, and keeps its own id and key in
   `shared.db`'s `setup` table. The administrator doesn't change in M5.
2. **Only the administrator's member rows count.** Shared tables still
   start with the writer, so a device may only change its own rows, and
   checkpoints work as before. `member` is `(device = writer, member,
   public, role, added_at, removed_at, removed_after)`. A device reads the
   administrator's records first, then trusts:
   - itself, with its own key;
   - the administrator, with the key it was given in the invite;
   - every device in the administrator's list, with the key listed there,
     up to `removed_after` once removed;
   - nothing else. Such a device's records are reported as ignored and
     never applied.

   Before a setup has an administrator, keys are trusted on first sight,
   as in M4. A device without an administrator adopts the device whose
   records list itself as administrator and this device, with this
   device's key, as a member. That device's key was trusted the same way.
3. **An invite** is a TOML file (`sietch invite <device>`, mode 0600)
   holding the device id to join as, the administrator's id and public
   key, a random 32-byte secret, and the administrator's destinations with
   their secret references. It holds no password. `sietch join <file>`
   writes `[device] id` and the destinations into `sietch.toml`
   (`--path` and `--password` override them per destination), pins the
   administrator, and publishes `sietch/<device>/join`: HMAC-SHA256,
   keyed by the secret, over `"sietch join v1\0" ‖ device ‖ "\0" ‖ public
   key`. The administrator's records pass checks the proof against the
   pending invite in constant time, adds the member row, and forgets the
   secret. A copied `device.pub` without the secret can't join.
4. **Removing** a device (`sietch devices rm`) marks its row removed, with
   `removed_after` set to the last of its records the administrator has
   applied. Its earlier rows stay, so its backups can still be browsed.
   Its later records don't count anywhere.
5. **Settings are records.** `config_edit (device = editor, scope, path,
   edited_at, text)` holds each device's latest edit of each config file
   (`sietch.toml`, `conf.d/<name>.toml`; `text` is NULL for a removed
   file).
   - Each pass, a device publishes the files whose text differs from what
     it last published or wrote (`config_seen`, not shared).
   - Then it writes the edits of its own files that hold: of the edits by
     the device itself and by the administrator, the newest by
     `edited_at`; equal times go to the greater editor id.
   - The unit is the whole file. Two edits of one file end the same on
     every device, and the older one is lost, not merged.
   - An edit is written only if the config still loads with it and still
     names the same device. An edit outside the config folder's files is
     refused.
   - `sietch config show|set --device` and `sietch rules … --device` read
     another device's files from these edits. Saving there (administrator
     only) commits an edit, which the device writes at its next sync.
6. **Staleness** is pure (`sietch-sched`):
   - A device is stale when its latest record is two days old.
   - A device with nothing to record says it's running every six hours.
   - A plan is stale a day past when it was due after its last success.
   - Manual plans, and plans that never succeeded (they show as failing),
     are never stale.
   - `sietch devices` and `sietch status --device` show both, from records
     and settings alone, so they work while the other device is off.
7. **Cleanup** applies a plan's retention only to snapshots whose host is
   the plan's device; before, it grouped every device's snapshots of a
   same-named plan by host. Once a setup has an administrator, only the
   administrator cleans up:
   - Other devices refuse `sietch cleanup` (a dry run still works) and
     don't queue one after a run.
   - The administrator queues a cleanup of each member's plan at most daily,
     by the member's retention from its settings, and records it in its
     own `cleanup (device, member, plan, cleaned_at)` rows.
   - `sietch cleanup <plan> --device` cleans one up now.
   - `check` doesn't exist yet. It will follow the same rule when it comes
     (M8).
8. **Schema 2.** The new tables are added by a second migration, and
   records carry schema 2: a sietch from M4 refuses them until it is
   updated, as ADR 0006 intends.

## Consequences

- The M5 test joins two devices through one shared folder and runs the
  scenarios end to end:
  - an intruder with the password but no invite is ignored;
  - a removed device's later records don't count;
  - a rule the administrator disables for the desk applies there;
  - two edits of one file end the same on both, whichever syncs first;
  - three days later the stopped desk shows as stale.
- Joining takes a sync on each side: the joiner publishes, the
  administrator admits it, and the joiner then reads the member list.
- Newest-wins uses each device's clock. A device with a clock far ahead
  wins every edit it makes; clock skew of minutes doesn't matter for
  settings people change by hand.
- A device edits its config by writing files, and the edit counts from
  the pass that notices it (within ten minutes, or at `sietch sync`), not
  from when the file was saved.
- Members can't change one another's settings, only their own. Handing
  the administrator role to another device, and cleaning up records older
  than every device's latest checkpoint, are left for later.
