# Backlog

## File-first delivery order

The [product plan](direction/files-first.md) defines the user flows and acceptance tests. See [decisions for review](direction/files-first-review.md) for provisional defaults. The sequence below is proposed. Backlog numbers are stable identifiers.

| Order | Work | Completion evidence |
| --- | --- | --- |
| Start | B-0013 and B-0012 read-only browsing | Disconnect and reconnect a test drive safely. Explain a selected, excluded and unreachable file using the same rules as backup. |
| Start in parallel | B-0014 direct storage and B-0015 1Password feasibility | Demonstrate a phone reading storage with all computers off. Record which access survives daemon restart and which provider prompts remain. |
| Next | B-0016 and B-0017 | Select one file, save it, edit it and see the pending change clear after the next confirmed backup. |
| Then | B-0014 and B-0015 integration | Open the exact saved file from a phone with all computers off and join a clean computer without mapping individual credentials. |

## B-0012: File browsing and coverage

- Status: Implemented in the working tree. Review coverage and saved-version navigation.
- Value: Browse local files beside saved versions and explain effective coverage, including inherited rules, routing changes and scan roots.
- Scope: Read-only listing, accessible status labels and links to the deciding rules. Keep the existing saved-file actions.
- Direction: [Files on the laptop](direction/files-first.md#2-ship-files-and-changes-on-the-laptop)

## B-0013: Removable sources and destinations

- Status: In progress. Linux enrollment and waiting are implemented. Physical reconnection, interrupted runs and the original warning need validation.
- Value: Treat an expected disconnection as waiting, preserve history and resume safely when the correct drive returns.
- Scope: Give independently removable sources separate plans, preview splits for existing mixed plans, defer only dependent work, preserve existing alerts and test wrong-volume and mid-run failures.
- Direction: [Removable drives](direction/files-first.md#1-make-status-trustworthy-and-fix-the-unplugged-drive-warning)

## B-0014: Open saved files on a phone

- Status: Prototype only. The direct reader works against a test provider. Phone enrollment, storage authorization and the phone app remain open.
- Value: Browse and open previously uncached versions from reachable storage with every household computer off.
- Dependency: Prototype direct catalog and snapshot reads, protected phone keys and revocable read-only storage credentials. No dependency on B-0007 or B-0010.
- Direction: [Mobile access](direction/files-first.md#3-open-a-saved-file-on-a-phone)

## B-0015: Password-manager-assisted device setup

- Status: In progress. Invite checks and 1Password access are implemented. Setup discovery and real vault testing remain open.
- Value: Start with 1Password, authorize once where supported and let Sietch discover and verify the credentials needed on a new computer.
- Dependency: Confirm unattended 1Password access and trusted invite delivery. Keep the current manual join path available.
- Direction: [Join a computer](direction/files-first.md#4-join-a-computer-through-the-password-manager)

## B-0016: Changes waiting for backup

- Status: Implemented in the working tree. Large-tree performance and reconnect behavior need validation.
- Value: Find new, changed and deleted paths, see which destinations are behind and distinguish unknown results from verified copies.
- Dependency: Share B-0012 selection evidence and B-0013 source identity. Test partial scans, equal timestamps, mixed destinations and an empty selection.
- Direction: [Evidence and edge cases](direction/files-first.md#evidence-and-edge-cases)

## B-0017: Back up a file or folder from Files

- Status: Implemented in the working tree. Preview, apply, retry and guarded undo are available.
- Value: Select a path, choose where to save it and start a backup without manually creating a rule and plan.
- Dependency: Use B-0012 to preview effective coverage and B-0016 to report progress. Test literal filenames, preserved exclusions, retry and undo.
- Direction: [File actions](direction/files-first.md#what-the-user-sees)

## Other planned work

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
