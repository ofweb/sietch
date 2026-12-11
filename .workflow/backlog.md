# Backlog

## B-0001: Linux daemon bootstrap, desktop menu entry, and diagnostics

- Status: Ready for Shape
- Value: Lets Linux users install once, launch Sietch from the application menu or CLI without manual systemd steps, and diagnose service or environment issues with redacted logs.
- Direction: [Onboarding and plugins](direction/onboarding-and-plugins.md)
- Feature Brief: [B-0001 brief](features/B-0001/brief.md)
- Relationships: Entry point for [B-0002](features/B-0002/brief.md) and [B-0003](features/B-0003/brief.md).

## B-0002: Native OS credential store and secret-provider onboarding

- Status: Ready for Shape
- Value: Seals plugin bootstrap and optional local secrets in Linux `systemd-creds --user` at runtime, supports multiple password managers in UI and CLI, and verifies access with redacted diagnostics.
- Direction: [Onboarding and plugins](direction/onboarding-and-plugins.md)
- Feature Brief: [B-0002 brief](features/B-0002/brief.md)
- Relationships: Builds on [B-0001](features/B-0001/brief.md); feeds secret selection in [B-0003](features/B-0003/brief.md) and plugins in [B-0004](features/B-0004/brief.md).

## B-0003: Guided destination onboarding, Google Drive sign-in, and recovery summary

- Status: Ready for Shape
- Value: Turns Google Drive and destination setup into one guided UI and CLI flow with embedded docs, in-flow OAuth sign-in, read-only or writable token storage, join support, and a recovery summary.
- Direction: [Onboarding and plugins](direction/onboarding-and-plugins.md)
- Feature Brief: [B-0003 brief](features/B-0003/brief.md)
- Relationships: Uses secret providers and diagnostics from [B-0002](features/B-0002/brief.md); shares onboarding contract with [B-0004](features/B-0004/brief.md).

## B-0004: WASM plugin host, Backblaze B2 add-only storage, and third-party plugins

- Status: Ready for Shape
- Value: Adds sandboxed WASM plugins with explicit capability grants, ships Backblaze B2 with add-only ransomware protection, migrates 1Password, Google Drive, and ntfy into shipped plugins, and supports third-party password managers and storage.
- Direction: [Onboarding and plugins](direction/onboarding-and-plugins.md)
- Feature Brief: [B-0004 brief](features/B-0004/brief.md)
- Relationships: Extends the onboarding and diagnostic model from [B-0002](features/B-0002/brief.md) and [B-0003](features/B-0003/brief.md).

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
- Value: Provides a Nix flake, NixOS module, system service, and an append-only backup gateway on an always-on home server for ransomware-resistant local backups.
- Direction: [Direction](direction.md#platforms-items-and-future-reach)

## B-0009: Additional storage and notification plugins

- Status: Ready for Shape
- Value: Expands storage reach through an rclone plugin and additional storage, password-manager, and notification channel plugins built on the WASM plugin host.
- Direction: [Direction](direction.md#platforms-items-and-future-reach)
- Relationships: Depends on [B-0004](features/B-0004/brief.md).

## B-0010: Phone backup and mobile web access

- Status: Needs Direction
- Value: Brings phone photos and folders into the household backup catalog through computer ingest, an installable mobile web UI, and Web Push alerts.
- Direction: [Direction](direction.md#open-questions)

## B-0011: Cloud photo ingest plugins

- Status: Needs Direction
- Value: Pulls photos from services such as iCloud Photos and Google Takeout into local folders so rules back them up and share them across the household.
- Direction: [Direction](direction.md#open-questions)
- Relationships: Depends on [B-0004](features/B-0004/brief.md).
