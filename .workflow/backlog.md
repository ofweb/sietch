# Backlog

## B-0005: macOS and Windows support

- Status: Ready for Shape
- Value: Brings sietch to the rest of the household's computers with portable paths, case-insensitive matching, launchd and Windows services, OS keychains, desktop notifications, and native installers.
- Direction: [Direction](direction.md#platforms-items-and-future-reach)

## B-0006: Registered items and on-demand versioned pushes

- Status: Ready for Shape
- Value: Lets users and scripts register namespaces and items, push numbered versions with labels, notes, hooks, and pinning, and wait until versions reach every destination.
- Direction: [Direction](direction.md#platforms-items-and-future-reach)

## B-0007: Tailscale live link between online devices

- Status: Needs Direction
- Value: Adds live progress, remote commands, and fast direct LAN copies when paired devices are online together, without requiring Tailscale for normal operation.
- Direction: [Direction](direction.md#open-questions)

## B-0008: Home lab packaging and append-only gateway

- Status: Ready for Shape
- Value: Provides a system service and an append-only backup gateway on an always-on home server for ransomware-resistant local backups. The Nix flake and NixOS and home-manager modules for the per-user daemon are done ([ADR-0019](decisions/adr/0019-nix-flake.md)); the gateway's NixOS module comes with it.
- Direction: [Direction](direction.md#platforms-items-and-future-reach)

## B-0009: Additional storage and notification plugins

- Status: Ready for Shape
- Value: Expands storage reach through an rclone plugin and additional storage, password-manager, and notification channel plugins built on the WASM plugin host.
- Direction: [Direction](direction.md#platforms-items-and-future-reach)

## B-0010: Phone backup and mobile web access

- Status: Needs Direction
- Value: Brings phone photos and folders into the household backup catalog through computer ingest, an installable mobile web UI, and Web Push alerts.
- Direction: [Direction](direction.md#open-questions)

## B-0011: Cloud photo ingest plugins

- Status: Needs Direction
- Value: Pulls photos from services such as iCloud Photos and Google Takeout into local folders so rules back them up and share them across the household.
- Direction: [Direction](direction.md#open-questions)

## B-0012: Recovery after reinstall

- Status: Ready for Shape
- Value: Verifies off-device access and restores selected data into a safe new location.
- Direction: [Choosing backups and recovering a computer](direction/backup-selection-and-recovery.md#recovery-after-a-reinstall)

## B-0013: Plan overview and local file browser

- Status: Ready for Shape
- Value: Finds a backup by app or path, explains selection with accessible row colours and keeps copy status separate.
- Direction: [Choosing backups and recovering a computer](direction/backup-selection-and-recovery.md#browse-the-local-files)

## B-0014: Local changes and one-off backups

- Status: Ready for Shape
- Value: Shows changes since a comparable copy and offers to rescan returning removable sources.
- Direction: [Choosing backups and recovering a computer](direction/backup-selection-and-recovery.md#local-changes-and-one-off-copies)

## B-0015: Shared defaults and agent guidance

- Status: Ready for Shape
- Value: Makes human and AI edits reviewable across plans without silently changing rule outcomes.
- Direction: [Choosing backups and recovering a computer](direction/backup-selection-and-recovery.md#human-and-ai-review)
