# Context

## Alert

- Meaning: An Alert is a shared problem record published by a device (such as a failed plan, held run, or failed check) that populates every device's Inbox.

## Catalog

- Meaning: A Catalog is the local database of every paired device's backed-up files, versions, runs, and status, rebuilt from signed records in storage.

## Check

- Meaning: A Check verifies a destination repository's integrity without changing stored backups.
- Avoid: restic check (in user-facing text).

## Cleanup

- Meaning: A Cleanup applies a plan's retention policy to a device's own repository and frees space from unreferenced data.
- Avoid: forget, prune (in user-facing text).

## Condition

- Meaning: A Condition is a device state requirement (such as AC power or an unmetered network) that makes a due plan wait before running.

## Copy

- Meaning: A Copy is a read-only local file or folder restored on this computer from another device's backups via a receive rule or one-off copy.
- Distinguish from: Home files, which are editable and backed up by their own device.

## Destination

- Meaning: A Destination is a configured storage location backed by a storage plugin where each paired device keeps its own encrypted repository and records.
- Avoid: repository (in user-facing text).

## Device

- Meaning: A Device is a computer (later also a phone) running sietch with its own signing key, repositories, plans, and config.

## Held

- Meaning: Held marks a completed run where a large share of files changed, disappeared, or became unreadable; cleanup keeps every earlier snapshot until the device releases it.

## Hook

- Meaning: A Hook is a user-configured command that runs before or after a plan backup or item push.

## Inbox

- Meaning: The Inbox is the view of current Alerts and attention items across every paired device, with inline actions on the device that owns each item.

## Item

- Meaning: An Item is a registered set of paths inside a namespace that a person or script pushes numbered versions of on demand.
- Distinguish from: Plan, which backs up rule-selected files on a schedule.

## Job

- Meaning: A Job is a single unit of daemon work—a plan run, push, restore, receive, cleanup, or check—executed in a worker process.

## Label

- Meaning: A Label is a human-readable tag attached to a pushed version or snapshot.
- Avoid: tag (in user-facing text).

## Namespace

- Meaning: A Namespace groups related items and defines shared defaults for their destinations, hooks, and kept versions.

## Pin

- Meaning: A Pin marks a version or snapshot so cleanup never removes it under retention rules.

## Plan

- Meaning: A Plan is a recurring backup from one device to one destination, defining its schedule, retention, conditions, and optional hooks or pings.

## Plugin

- Meaning: A Plugin is a sandboxed WASM add-on (shipped or third-party) that provides storage, secret resolution, notifications, matchers, hooks, or ingest under explicit capability grants.

## Preview

- Meaning: A Preview evaluates rules against this device's files without writing backups, showing each path's status and deciding rule.

## Priority

- Meaning: Priority orders queued jobs into urgent (pushes, restores), normal (runs, receives, cleanups), and background (checks); order within a priority is set explicitly without dragging.

## Queue

- Meaning: The Queue holds a device's running, waiting, and recent jobs in execution order, allowing at most one active job per destination.

## Receive

- Meaning: A Receive keeps read-only copies of another device's backed-up files up to date on this computer using receive rules or a one-off copy.

## Record

- Meaning: A Record is an immutable, signed, encrypted file a device publishes beside its backups containing catalog, status, alert, or settings changes.

## Rule

- Meaning: A Rule matches paths by pattern, metadata, marker file, or gitignore status to include, exclude, or route files to plans; rules evaluate in list order where the last match wins.

## Run

- Meaning: A Run is one execution of a plan, recording its snapshot, timing, and added, changed, or removed files.

## Secret reference

- Meaning: A Secret reference is a URI such as `op://sietch/drive/token` or `keychain://op-token` that tells sietch where to resolve a secret in memory without storing plaintext in config.

## Setup

- Meaning: A Setup is the group of paired devices sharing destinations, read keys, and a common catalog; every device in a setup can see all of its files.

## Snapshot

- Meaning: A Snapshot is one saved point-in-time state of files inside a restic-format repository, created by a plan run or item push.

## Stale

- Meaning: Stale marks a device or plan that has not completed a successful run within its expected window.

## Version

- Meaning: A Version is a numbered snapshot (v1, v2, ...) created by pushing an Item, optionally carrying a label and note.
