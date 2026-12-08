# Architecture Decision Records

Significant technical decisions that code depends on are recorded here. High-level
product and UX design lives in [DESIGN.md](../../DESIGN.md).

To add a new record, copy [0000-template.md](0000-template.md) to the next
four-digit number and add a row to the index below.

## Index

| ADR | Title | Status | Date |
|---|---|---|---|
| [0001](0001-one-binary-and-crate-layout.md) | One binary and three-layer crate layout | accepted | 2026-12-04 |
| [0002](0002-rule-engine-semantics.md) | Rule engine semantics: list order and subtree pruning | accepted | 2026-12-04 |
| [0003](0003-restic-and-rclone-engine.md) | Use restic and rclone as the backup and storage engine | partly superseded by 0005 | 2026-12-04 |
| [0004](0004-folders-cover-their-contents.md) | Folders cover their contents | accepted | 2026-12-04 |
| [0005](0005-storage-through-rustic.md) | Storage through rustic_core | accepted; decision 4 superseded by 0008 | 2026-12-05 |
| [0006](0006-shared-state-as-sqlite-records.md) | Shared state as SQLite session records | accepted; details settled by 0010 | 2026-12-05 |
| [0007](0007-linux-first-then-macos-and-windows.md) | Linux first, then macOS and Windows | accepted | 2026-12-05 |
| [0008](0008-storage-providers-as-plugins.md) | Every destination is a storage plugin | accepted | 2026-12-05 |
| [0009](0009-the-daemon-and-its-workers.md) | The daemon owns the queue; jobs run in worker processes | accepted | 2026-12-06 |
| [0010](0010-records-keys-and-sync.md) | Records, device keys and sync as built | accepted; trust and layout superseded by 0011 | 2026-12-06 |
| [0011](0011-devices-and-read-keys.md) | Devices, pairing and read keys | accepted | 2026-12-07 |
| [0012](0012-google-drive.md) | Google Drive as a destination | accepted | 2026-12-07 |
| [0013](0013-web-ui-api-and-sign-in.md) | The web UI's API, sign-in and live updates | accepted | 2026-12-07 |
| [0014](0014-getting-things-back.md) | Browsing runs, comparing, downloading and restoring in place | accepted | 2026-12-07 |
| [0015](0015-rules-in-the-browser.md) | Rules in the browser, saving through tests, and config history | accepted | 2026-12-07 |
| [0016](0016-receiving.md) | Receiving: copies of other devices' files, from their backups | accepted | 2026-12-08 |
| [0017](0017-held-runs-and-alerts.md) | Held runs, alerts as records, checks and notifications | accepted | 2026-12-08 |
