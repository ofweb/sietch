# Household management and virtual collections

Part of [Direction](../direction.md). This proposal extends [backup selection
and recovery](backup-selection-and-recovery.md) after 0.1.

From the laptop, check every backup, fix a failed job on the NUC and open
an invoice without remembering where it lives. From the NUC, do the same
for the laptop. Neither computer needs to be in charge.

## Connect and manage devices

Sign in to Tailscale, install Sietch and enable the integration. Use the
local Tailscale API to discover reachable Sietch services. Show friendly
device names, MagicDNS names when available, connectivity and last contact.
Use stable device identities so a reused name cannot redirect a command.

**Anyone allowed to connect can fully administer Sietch.** Assume one
owner across authorised devices. Use Tailscale grants or ACLs to restrict
who can reach the service. There are no Sietch logins, roles, permission
tiers or additional pairing prompts for live access. Explain this before
enabling access, particularly on a shared tailnet.

Keep local access local. Expose remote UI and API access only through
Tailscale, verify the authenticated peer through Tailscale and reject
unverified requests. Never expose the service on the ordinary LAN or
public internet. Protect browser actions against cross-site requests.
A compromised authorised device can administer every reachable peer.
Revocation cuts off live access but cannot recall copied files or keys.
Preserve independent append-only protections, encrypted catalog records,
sealed read keys and off-device recovery material. Backup pairing still
governs access to stored records. Local schedules, checks and restores
from accessible storage continue when Tailscale is down.

The web UI and CLI use the same commands. The serving daemon routes each
request locally or over Tailscale to the selected daemon. The target
validates and runs the operation with its own OS access and secret store.
Keep existing secrets on that machine and redact diagnostics. Show the
target and consequences before destructive actions. Closing the controlling
laptop leaves a job running on the NUC. Reconnect to its progress and result.

From either machine, support the full set of Sietch operations.

- Browse the target filesystem, create, edit or delete plans, test rules
  and preview affected paths. Manage schedules, retention and cleanup.
- Configure destinations, credentials, device settings and updates.
- Start, pause, cancel and retry backups. Run integrity checks, inspect
  logs and diagnostics, transfer files and restore to a chosen device.

An always-on NUC can host the web UI for a phone on Tailscale, store
backups, keep local copies, monitor the household, send notifications or
run an append-only gateway. Every other device can operate without it.

## See the whole household

Open **Overview** and **My files** on **All devices**. Select a computer
to narrow the view and mark the one serving the UI. Keep Backups, Activity,
History, Restore, Devices, Destinations and Settings accessible. Search
across devices by app, file, path, rule or backup. When creating a backup,
choose the source first and show its disks, paths and rules.

Show problems and active transfers first. For each device and plan show
destination, last success, latest scan, next run, progress, failures,
retry options, retention, storage use, integrity checks and recovery
readiness. Use the same scope for totals, filters and rows. Distinguish
healthy, overdue, failed and unknown backups from device connectivity.

While connected, show live progress and current files. On disconnect,
retain known entries and show when the device last reported, when each
copy succeeded and which versions are accessible. Label cached data as
last known. An offline device proves neither failure nor current health.
Disable commands requiring a live target and explain why. Refresh on
reconnection. Never infer deletion from a missing device or partial scan.

## Organise My files

Define a virtual collection once and share its definition across devices.
For example, combine Laptop `~/Documents`, NUC `/mnt/storage/Documents`
and NUC `/mnt/archive/Old Documents` under **Documents**. Photos and
Projects can have their own roots. Merge folders recursively by relative
path. **Devices** still opens the original trees. Changing a collection
does not move files, change rules, start sync or alter backup history.

Show device badges on each row. Expand it to see every original path,
availability, modification time, size, backup status and version history.
Keep each origin independent, including two roots on the same machine.

| Same relative path | Presentation |
| --- | --- |
| Identical content verified by hash | Show Passport.pdf once with both locations. |
| Different content | Expand Budget.xlsx into two variants with device, path, time and size. |
| Equality unknown | Keep both entries visible until verified. Name, size and date alone are insufficient. |
| A file and a folder share a name | Expose both and keep the folder browsable. |

Open either variant, compare where supported, download both under distinct
names or give one a collection-only alias. Never silently pick the newest
or overwrite a variant. If one copy changes, split the row when detected.
If the contents match again, collapse it without merging histories.

## Access a version anywhere

For the requested version, prefer a verified local copy, then a direct
transfer over Tailscale, then accessible backup storage. If only an older
copy is available, show its date and ask before using it. A catalog entry
alone does not guarantee access to the bytes.

- **Open on demand** previews, streams or downloads a file.
- **Keep a copy on this device** uses receive rules to maintain a read-only
  copy from a chosen origin.
- **Restore** creates an independent, editable copy. Choose the source,
  backup, version, target device and folder separately. Preview paths,
  space and conflicts on the target. Default to a new folder. Let the
  target restore from storage even if the original computer is offline.

Writing new files directly into a collection remains an open question.
Choosing a default write destination would need an explicit policy.

## Delivery and acceptance

Keep the clean-install recovery test first. Build Tailscale administration
(B-0007) and the household view (B-0016) before collections (B-0017) and
version access (B-0018).

1. Manage the NUC from the laptop and reverse the roles. Start a backup,
   close the UI and reconnect. Verify the same job in the CLI. Deny
   Tailscale access and verify that remote commands stop working.
2. Disconnect the NUC. Check timestamps and totals from the laptop.
   Restore a saved NUC file to a new laptop folder without Tailscale.
   Reconnect and verify that live status returns.
3. Add identical files, then change one and change it back. Verify both
   histories survive every transition. Test unknown content and two
   different files with the same name. Download both without data loss.
4. Open a file directly, keep a read-only copy and restore an editable
   copy. Verify that an older backup is never substituted silently.
