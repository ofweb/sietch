# Direction

## Goal

Sietch keeps a household's computers backed up off-site in an open format and lets any paired computer browse, compare, receive, and restore every device's files and history without a central server. Open Sietch on the laptop or the NUC to see the same household, find a document without knowing where it lives and fully manage either machine.

## Intended end state

### Backups, catalog, and receiving

Every computer runs sietch and chooses what it backs up with ordered [rules](context.md#rule) that route files to [plans](context.md#plan). Each plan backs up to one [destination](context.md#destination) on a schedule with retention and [cleanup](context.md#cleanup). Each device owns its own restic-format repository in every destination so plain `restic` can always verify and restore the data.

After every run, each device publishes signed, encrypted [records](context.md#record) beside its backups. Every paired computer reads every other device's records into a local [catalog](context.md#catalog), so any computer shows every device's files, versions, changes, and health even when the others are offline. Computers can also pull read-only [copies](context.md#copy) of another device's backed-up files through [receive](context.md#receive) rules or one-off copies without two-way sync conflicts.

### One household across devices

Overview and My files start with **All devices**. [Household management and virtual collections](direction/household.md) describes live administration in both directions over Tailscale, last-known status when computers go offline, and a single Documents folder that preserves each file's origins and history.

### Safety and recovery

Backups resist dead disks, stolen computers, locked cloud accounts, mistakes, and ransomware. Storage providers that support add-only access prevent a device from deleting history; each device cleans up only its own repository; and [held](context.md#held) runs pause cleanup when a large share of files changes or becomes unreadable. Several destinations can hold independent copies, and periodic [checks](context.md#check) plus an [inbox](context.md#inbox) and desktop or external notifications surface problems early.

### Onboarding, secrets, and plugins

A technically capable user moves cleanly from downloading `sietch` to a verified first backup through the web UI or matching CLI commands, starting with Linux. Sietch handles daemon setup transparently, seals bootstrap and optional local secrets in the native OS credential store, supports multiple password-manager and storage [plugins](context.md#plugin) through one self-onboarding contract, and exposes full redacted diagnostics whenever anything runs or fails. See [Onboarding and plugins](direction/onboarding-and-plugins.md).

### Platforms, items, and future reach

Linux comes first, with macOS and Windows following through platform services, native keychains, and portable paths. Registered [items](context.md#item) let scripts and people push numbered [versions](context.md#version) on demand with hooks and pinning. Later capabilities include Nix and home-lab append-only gateway support, phone upload and web access, more storage and notification plugins, and photo ingest.

## Choosing backups and recovering a computer

People should be able to see which files a backup selects, what changed locally and which versions they can recover. [Choosing backups and recovering a computer](direction/backup-selection-and-recovery.md) describes the proposed file browser, independent plans, one-off copies and recovery after a reinstall.

## Boundaries and tensions

- **No two-way file sync:** every file has one home device where it changes; received copies are read-only, avoiding merge conflicts by design.
- **One owner, no central server.** Tailscale authenticates live remote access. Anyone allowed to reach the management service has full control. Sietch adds no accounts, roles or live pairing step. Peer lists and sealed read keys still protect the backup catalog. Local backups and recovery work without a tailnet.
- **Open format and no lock-in:** backups stay readable by plain `restic`; sietch will not ship a shared Google OAuth client ([PDR-0001](decisions/pdr/0001-user-owned-google-oauth-client.md)).
- **UI first, full CLI parity:** the web UI and CLI share one daemon protocol, and no UI screen uses drag-and-drop.
- **Character vs. ornament:** the web UI looks like a control-room console, but decoration appears only where it shows state ([PDR-0003](decisions/pdr/0003-console-look.md)).
- **Usability vs. secret safety:** onboarding must remove shell workarounds while keeping plaintext secrets off disk and out of diagnostic logs ([PDR-0002](decisions/pdr/0002-secret-store-control-and-redacted-diagnostics.md)).

## Open questions

- **Remote sign-in over Tailscale:** Google Drive OAuth redirects to `127.0.0.1` on the signed-in computer; how to authorize another computer remotely from a browser remains open.
- **Storage plugin throughput:** whether `local` moves into WASM depends on streaming throughput once the plugin host is measured.
- **Phone workflow and photo ingest:** which upload apps and phone-app photo buckets to support, and whether a dedicated mobile app is ever needed.
- **Large fleet overview:** how the Overview layout scales past a handful of devices and plans.
