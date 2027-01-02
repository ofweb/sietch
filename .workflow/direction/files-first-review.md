# File-first decisions for review

See the [plan](files-first.md) and [backlog](../backlog.md#file-first-delivery-order) for delivery order and tests.

## Confirmed decisions

- **Phone access must work with all computers off.** After enrollment the phone must be able to retrieve an uncached version from reachable storage.
- **Start with 1Password.** Aim for one authorization and automatic credential lookup. Test unattended access separately from interactive sign-in.

## Proposed defaults for review

- **Separate plans by source drive.** Guided setup keeps internal folders and independently removable drives in separate plans. Existing mixed plans remain intact until the user approves a split. This lets laptop backups continue when a drive is away.
- **Phone access scope.** Grant read-only access by repository and show the scope before approval. Revocation cannot erase downloaded data. Choose the first storage provider and browser or native client after a direct-read prototype.

- **Backup scope.** Selecting one file changes coverage only for that file. Running the backup may process other files already in the same plan. Show this before confirmation. A strictly single-file snapshot would need a separate retention and history design.
- **Status colors.** Use green for confirmed matches, amber for pending changes, grey for uncovered or excluded paths, blue for disconnected media and red for errors. Pair every color with text. Show “No change detected” when only size and time match. Avoid downloading an entire backup just to paint the listing green.
- **Drive reminders.** Enroll removable drives explicitly. Expected absence is quiet unless the user opts into reminders. A substituted drive, failed read or interrupted backup remains visible. A stale warning from the original incident requires diagnosis before it can be resolved.
- **Navigation.** Make Files the everyday entry point, with Changes one click away. Keep the existing advanced configuration and history accessible. Preview how this works on a phone and desktop before moving navigation.

## Evidence to collect during implementation

| Item | Record for review |
| --- | --- |
| B-0013 | Reproduce the original warning separately for an absent source and destination. Capture the alert type, plan outcome and reconnect behavior with identifying paths removed. |
| B-0012, B-0016, B-0017 | Show one file going from uncovered to saved to edited to saved again. Include the winning rule, an unchanged sibling, a failed destination and a cancelled scan. |
| B-0014 | Open two uncached PDF versions with all computers off. Revoke storage access and verify that new reads fail. |
| B-0015 | List the 1Password prompts on a clean computer, what survives reboot and how revocation behaves. Keep tokens, invites and vault contents out of the report. |

## Working tree evidence

The [file guide](../../docs/files.md) covers the UI and CLI. Tests use
disposable configurations and repositories. No installed daemon, existing
configuration, personal backup or private vault was used.

| Area | Automated evidence | Still open |
| --- | --- | --- |
| Local files and changes | [Catalog tests](../../crates/sietch-cli/tests/catalog.rs) cover literal filenames, untouched siblings, equal-size edits with preserved timestamps, verification, pending changes clearing after backup, exclusions and undo after a later edit. [Browser tests](../../web/tests/15-local-files.spec.ts) cover rule navigation, backup and cancellation. | Measure large scans. Pages are bounded but a scan still collects paths and catalog entries in memory. A missing scan root stays uncertain. |
| Drives | Isolated Linux tests cover a missing source with and without its mount directory, an absent destination, waiting work, and unrelated work continuing. | Try a physical disconnect during transfer, a different drive in the same slot and reconnection. Diagnose the existing alert before changing its disposition. Opt-in reminders remain open. |
| Phone | The [direct reader test](../../crates/sietch-reader/tests/direct.rs) reads two exact PDF versions from a simulated HTTP provider after dropping the owner and deleting the originals. It rejects missing versions, a wrong signer, rollback and revoked access. | Choose a phone platform and provider grant. Verify metadata scope, device enrollment, secure storage and opening an uncached PDF on an actual phone. Phone-width browser tests only check layout and interaction. |
| 1Password | [Onboarding tests](../../crates/sietch-cli/tests/onboarding.rs) simulate access denial, approval, revocation and incomplete metadata. The [Drive integration test](../../crates/sietch-cli/tests/gdrive.rs) joins a second device using fake provider programs, reads a peer file and backs up after restarting its daemon. | Use a disposable read-only vault to measure actual prompts, desktop app access, logout, reboot and revocation. Named setup discovery remains open. Trusted invite delivery and cloud sign-in are separate steps. |

The file-first work covers B-0012 through B-0017. B-0005 through B-0011
remain separate projects in the backlog.

## Verification record

- The workspace run passed 308 Rust tests. After adding a regression for preserving earlier destinations when protecting another copy, all seven CLI catalog tests passed.
- The web production build passed. Playwright passed 90 tests across desktop light, desktop dark and phone width. The saved-file navigation test targets the exact Files link because Overview also offers Browse files.
- Formatting, Clippy with warnings denied, the pure-crate WebAssembly build, generated API types and the configuration documentation tests passed.
- The direct reader test also removed one snapshot and checked that the other version remained readable before revocation.
