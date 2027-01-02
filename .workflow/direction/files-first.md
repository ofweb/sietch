# Start with files

Proposed product plan for [Sietch](../direction.md). The end-to-end test passes when someone can select a PDF on a laptop, back it up, turn off every computer, open that exact version on a phone, then restart the laptop, edit the original and find the outstanding change on the next scan.

The [backlog](../backlog.md#file-first-delivery-order) tracks the work. [Review notes](files-first-review.md) collect the decisions to revisit. This proposal preserves existing backup formats, rule order and pairing.

## What the user sees

Open **Files** on this computer. Browse a folder even if it has never been backed up. Switch to **Saved versions** to browse the catalog by device and date, including files that are gone locally. Keep the current path when switching. Other computers show saved versions with a last update time. Only a computer inspecting its own filesystem can report live changes.

Example after editing a file and unplugging a camera drive

| File | Status | Latest saved copy | Action |
| --- | --- | --- | --- |
| Documents/trip.pdf | Amber · Changed | Home NAS, yesterday | Back up now |
| Documents/tickets.pdf | Green · Up to date | Home NAS, 10 minutes ago | Open saved copy |
| Documents/map.pdf | Amber · New | None | Back up now |
| Downloads/guide.pdf | Grey · No rule | None | Back up… |
| Documents/cache/tiles.db | Grey · Excluded | None | Show why |
| Camera drive | Blue · Disconnected | Sunday, 218 files | Browse saved files |

Use icons and text alongside color. Make the status and its explanation accessible by keyboard and screen reader. On a narrow screen, keep the name and status together and move secondary details into the file view.

Select **trip.pdf** to see “Documents includes this file. Home NAS backs it up hourly. The last saved copy is from yesterday.” Show the next scheduled run, versions, and each destination's status. **Show why** opens the matching rules in order, highlights the deciding rule and any routing changes, and links directly to the rule editor. Explain inherited folder matches and distinguish an explicit exclusion from no matching rule.

**Back up…** asks where to save the file or folder. Suggest an existing schedule for that location and show the next run and retention in plain language. Offer setup inline if there is no destination. Preview exactly what changes before saving, especially overrides of exclusions. Reuse an existing plan only when the source volumes can be backed up together. For a single file, create an exact match that escapes special characters and leaves siblings alone. Save through the existing configuration history, then run the affected plans. Show the scope if other pending files will run too. **Back up now** on a covered file runs its plans without editing rules.

Before saving, run the proposed configuration through the [real traversal rules](../../docs/rules.md#where-the-walk-starts). A broad rule such as `name:*.pdf` can match a file outside every scan root. Show **Outside scanned folders** with a way to include the path. A received copy should instead link to its home device. For a folder, preserve existing exclusions by default and preview the affected paths and destinations. If that cannot be represented safely, show the conflict before writing. Revalidate against concurrent edits. Cancel leaves configuration untouched. If a run fails after saving, offer retry without adding a second rule, or undo the configuration change without deleting saved copies.

Keep Rules, Plans and Destinations available under Settings. Existing configurations retain their meaning. No automatic rewrites. Overview leads with **Changes waiting**, **Needs attention** and **Browse files**.

## How to decide what is saved

Maintain separate answers for selection, saved versions and availability. A rule predicts future backups. Only a committed file entry establishes that a copy exists. A disconnected destination can have a known saved copy that cannot be opened right now.

- Compare a bounded local scan with the latest applicable snapshot for each selected plan and destination. Use the existing rule evaluator and backup traversal semantics. Browse uncovered siblings on demand without indexing the entire disk. Keep local observations private and rebuildable.
- Show **Up to date** only when all intended copies match the observed version. Show **1 of 2 current** if a second copy is pending. Count a file once in Changes and list each outstanding location in its details. Preserve access to older copies after rule changes.
- Use size and modification time to find likely changes cheaply. Define and test how to confirm content against repository data before claiming a verified match. Show **Checking**, **Unknown** or **Couldn’t read** when evidence is incomplete. Never advance status just because a job finished. Recheck files edited during a run.
- **Changes** filters new, modified and locally deleted paths. List excluded and uncovered files separately. Only infer deletion after a complete scan of the correct mounted source. Explain that a local deletion affects the next snapshot and older versions remain subject to retention.
- Show folder counts, scan progress and last scan time. Refresh on demand, after a run, on reconnect and periodically. Start with scans, then add filesystem events if latency warrants it. Partial scans never produce an all-clear.

### Evidence and edge cases

The [backup worker](../../crates/sietch-daemon/src/work.rs) selects paths and removes received copies. Reuse that selection logic. Join observations to catalog history by device, path, plan and destination. Treat a scan as belonging to one configuration revision and mounted volume. Discard stale results if either changes. Store only rebuildable local observations in `local.db`. Keep unbacked filenames out of shared records and notifications.

| Observation | Result and action |
| --- | --- |
| A selected local file has no saved version at any intended location | **New**. Queue its plans on request. |
| One of two locations has the current version | **1 of 2 current**. Name the missing or outdated location and its next attempt. |
| A scan finds equal size and time only | **No change detected** with scan time. Reserve green **Up to date** for confirmed matches. |
| A scan fails, is cancelled or loses its mount | Keep the last known history and flag incomplete results. Never infer absence from the gap. |
| A rule stops selecting a previously saved path | Show its current coverage and retained history. Do not report a local deletion. |
| The last selected file was deleted | Show **Deleted locally** and the saved version. The worker currently rejects an empty selection. Explain why the run cannot record this deletion and offer restore or review of coverage. Never silently create an empty snapshot. |
| A run is held for review | Show the recorded version and the hold together. Keep the existing release and cleanup safeguards. |

The [protocol](../../web/src/api.generated.ts) exposes a chunk-based content identifier on some file versions. Do not compare it to a whole-file digest. First test an explicit **Verify** action that compares a stable local file against bytes streamed from the selected saved version. If the file changes during comparison, discard the result. Avoid bulk downloads on refresh. Evaluate cheaper equivalent checks separately. Include a same-size edit with preserved modification time in tests.

For deleted paths, compare against the last complete selection, preserving uncertainty when rules, source identity or readability changed. Clear the pending deletion only after a later complete snapshot reflects it or the user explicitly retires coverage. A rename can appear as a deletion and a new file in the first release.

## Delivery order

### 1. Make status trustworthy and fix the unplugged-drive warning

First reproduce the warning with a removable source and separately with a removable destination. Trace the run, held-run and Inbox paths. Let users mark an existing source or destination as removable and confirm the volume by a stable identifier. Recheck identity before reading or writing, even if the mount directory exists.

**Keep independently removable sources separate.** In guided setup, give each enrolled removable source volume its own plan per destination. Folders on the same drive may share one. Keep internal folders in their usual plan, even when both plans use the same destination and schedule. Show the user the drive name and schedule without requiring them to manage extra plans. A removable destination can still receive multiple plans.

For existing mixed plans, offer **Split by drive** with a preview of the new coverage, schedules and retention. Keep the original plan for internal files where possible. Preserve access to earlier snapshots under the original plan and explain how retention will affect them. Check for duplicate or lost coverage and flag expected mass removals before applying the split. Never bypass hold safeguards. Require explicit confirmation and support configuration undo.

An expected absence shows **Disconnected** with the last successful backup. Defer affected work, keep unrelated plans running and coalesce missed runs on reconnect. For an existing mixed plan, defer the affected plan and name the other folders waiting until the user chooses to split it. Never turn absence into deletions, an empty snapshot, cleanup, or a write to the underlying mount directory. Keep genuine failures visible, including a different drive at the same path, lost permissions or removal during a run. Reconcile only the corresponding absence warning after confirming its cause. Offer an optional overdue reminder.

The [walker](../../crates/sietch-walk/src/lib.rs) records unreadable roots and the worker starts with roots across plans. Determine which plans actually depend on the enrolled volume before deferring work. Account for nested mount points under a broader rule. Block scheduled checks and cleanup on absent destinations too. Preserve [held runs and alert history](../decisions/adr/0017-held-runs-and-alerts.md). Do not send a success ping for deferred work or hide a real failure behind a later disconnection. Explain that external overdue monitors may still alert.

In parallel, prototype Files and Changes at phone and desktop widths in both themes, covering empty, loading, populated and error states. Define one daemon response for the UI and CLI with rule evidence, observed version, saved copies, availability and scan time.

**Pass when** internal files continue backing up while either of two separately enrolled drives is absent, unplugging an enrolled drive between runs causes no failure alert, a substitute drive is refused, and reconnecting the original triggers one safe catch-up. A missing ordinary folder still raises a warning.

### 2. Ship Files and Changes on the laptop

Extend the existing [Files screen](../../web/src/pages/Files.tsx) and catalog history. Add local browsing, rule explanations and change counts first, then enable preview, save and run. Use the same operations from the CLI. Keep filesystem browsing restricted to authorized local sessions. A phone session must never gain live filesystem access.

Deliver in three independently testable steps. First, show a read-only local listing and **Show why**, including empty folders and paths outside coverage. Second, add the Changes list, location counts, last scan time and refresh. Third, add backup actions, the configuration preview and undo. Keep saved history, compare, download and restore working throughout. Test real browser flows at phone and desktop widths with the same fixtures as the CLI.

**Pass when** a user can protect one file without visiting Settings, see which rule wins, edit it, find it under Changes and watch it clear only after the new version is recorded. Test overlapping rules, an excluded sibling, failed reads, a skipped file, two destinations and a file edited mid-run.

### 3. Open a saved file on a phone

After initial enrollment, the phone must browse and open saved files with **every household computer powered off**. The phone needs a network connection to a destination holding the requested version. A copy stored only on an unplugged disk stays unavailable. Show which destinations can serve a phone when choosing where to back up.

Start a direct storage prototype alongside step 1. Use one supported cloud destination and an independently installed phone client. Evaluate a browser client first and use a native client if browser storage access or key protection is inadequate. The existing daemon download route requires a running computer and cannot satisfy this test. Keep the local administration interface private.

1. Choose **Connect phone** while a trusted computer is online. Review which repositories the phone can read. Provision separate read-only storage access and device-bound access to the necessary read keys. Protect credentials with the phone's secure storage. Keep signing keys, write access and administrative credentials off the phone.
2. On the phone, fetch and validate [shared records](../../docs/shared-state.md) directly from storage, build the catalog and show the last successful refresh. Choose **Laptop → Documents → trip.pdf → Open saved copy**. Show version time and location, allow older versions, and read the selected snapshot directly. Never silently substitute another version.
3. Document how to revoke provider access and [repository access](../decisions/adr/0011-devices-and-read-keys.md). Explain the limits of revocation for previously downloaded data and keys. Test expiry, unavailable storage, rejected records and missing snapshots.

**Pass when** a phone enrolled before two distinct PDF versions were saved can discover and open both with all computers off and no cached copies. Compare the downloaded bytes with each original. Verify the phone cannot write or delete objects and that revoked provider credentials cannot fetch new data. Phone uploads remain in B-0010.

### 4. Join a computer through the password manager

Start with **1Password**. Run a feasibility test alongside step 1. The [current 1Password flow](../../docs/1password.md) requires the CLI and a manually issued service account token. Test interactive approval separately from unattended access after logout and reboot. Record which steps the provider actually permits Sietch to automate.

Use the existing [invite inspection](../../crates/sietch-daemon/src/onboarding.rs) to enumerate provider schemes, credential references and sign-in requirements. Try this with a normal invite first. For discovery from the password manager, offer a named setup entry pointing to the appropriate household and provider references. Write it only with explicit permission. Support a read-only vault through guided creation or direct invite import. Never put a reusable pairing secret in that entry.

Keep [device pairing](../decisions/adr/0011-devices-and-read-keys.md) separate from vault access. The existing invite contains a target-specific secret. Deliver it through a trusted channel, confirm the inviter and target, and preserve the existing proof and sealed read-key process. Provider discovery alone must never authorize a device. Show **Waiting for approval** separately from **Credentials missing**. Do not manufacture a password for a peer or replace a missing recovery secret.

On a fresh computer, choose **Join existing setup**, authorize the provider, select the setup if ambiguous and complete trusted device approval. Sietch resolves the referenced credentials, verifies each destination, creates a fresh local device identity and loads the catalog. Show only exceptions, such as a missing item, a machine-local credential or required cloud sign-in. Retry just the failed step. Never copy another computer's signing key.

Follow [PDR-0002](../decisions/pdr/0002-secret-store-control-and-redacted-diagnostics.md). Request minimal access, seal any persistent bootstrap credential in the OS store and redact diagnostics. If a separate token is unavoidable, guide that one provider step in-app and explain why it is needed.

Test with a disposable vault and two test devices. Compare interactive access with the existing service account path. Record prompts, provider permissions, CLI availability to the daemon, access after restart and what happens on revocation. Test missing plugin metadata explicitly so an incomplete credential inventory cannot pass verification. Preserve completed non-secret steps on retry. Let the user select this computer’s own folders and schedule before enabling backups.

**Pass when** a fresh Linux installation can open an existing saved file without manually mapping each secret, then run a scheduled backup after restart. Test a locked vault, denied approval, revoked access, missing references and a read-only vault. Report any remaining manual provider steps before promising one-prompt setup.
