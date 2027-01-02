# Check and back up a file

Open **Overview → Browse files** to start in your home folder. In **Files**,
switch between **Local files**, **Changes** and **Saved versions**. Only this
computer can inspect its current files. For other devices, the catalog shows
what they last reported. Opening a saved version also requires access to the
destination.

## Is this file protected?

Select **Show why** next to a file. Follow the numbered links to inspect
the [rules](rules.md) that include, exclude or route it. A matching rule
can still leave a file outside every folder Sietch scans. An included folder
can contain excluded files. For a received copy, follow the link to the
original device's versions.

| Label | What it means |
| --- | --- |
| No rule, Excluded, Outside scanned folders | Current coverage skips this path. Check Saved versions for older copies. |
| New, Changed | At least one intended copy needs a backup. |
| Copies differ | Check each plan and destination in the details. |
| No change detected | Size and modification time match. An edit that preserved both could still be missing. |
| Up to date | Sietch compared the file contents with the saved copies and found a match. |
| Deleted locally | A scan found a previously saved path missing. Older versions remain subject to retention. |
| Disconnected | Sietch is waiting for an enrolled drive. |
| Unknown, Couldn’t read | There is insufficient evidence to say the file is current. |

**Verify contents** reads the saved file and compares it with the local
file. This can download the whole file. Verification applies to the selected
version and local file at the time of comparison. Repeat it after an edit.
A successful backup alone does not turn a metadata match green.

```sh
sietch files ~/Documents
sietch explain ~/Documents/trip.pdf
sietch history ~/Documents/trip.pdf
sietch verify-file ~/Documents/trip.pdf --plan docs
```

The verification command exits with 0 for a match and 3 for different bytes.
An error reading either copy is a separate failure.

## Find pending changes

Open **Changes** and filter by status. A path appears once, with details for
each destination. Refresh after an edit. Scans walk the configured folders
and can take time on large trees. A cancelled or incomplete scan cannot
establish that everything is saved. An empty selection cannot produce a
backup. If you deleted the last file, review coverage or restore it.

```sh
sietch changes
sietch changes --filter changed
sietch changes --filter deleted --json
```

Other filters are `new`, `partial` and `unknown`. Use the reported
`--offset` for the next page of files or changes.

## Add coverage

Choose **Show why**, select an existing plan or create one for a configured
destination, then review the schedule, retention and scope. For a folder,
the preview counts selected paths including directories and shows up to 12
examples. Existing exclusions still apply. For a file, punctuation such as
`[` and `*` is literal. Review any warning about overriding an exclusion.

**Save and back up** saves the rule and queues the **entire plan**.
Other pending files in that plan may also be backed up. For a covered path,
use **Back up entire plan** to run it without changing settings.

```sh
sietch protect ~/Documents/trip.pdf --plan docs
sietch protect ~/Documents/trip.pdf --plan docs --apply
```

The first command previews. The second previews again, saves and queues.
To preview a new plan called `travel` using an existing destination called
`nas`, run `sietch protect ~/Trips --plan travel --new-destination nas --schedule daily`.
Add `--apply` to accept. Check progress in **Queue** or with `sietch status`.
If the backup fails, retry with `sietch run travel --wait`. To undo the
settings edit, use **Undo rule change** or the printed
`sietch config revert <id> --latest-only` command. It refuses to overwrite a
later edit. Undo leaves saved versions in place.

## Use a removable drive on Linux

Connect the drive and select **Removable drive**. Enroll the mounted
filesystem using its mount point and UUID. A source holds originals.
A destination stores backups. Keep independently removable sources in
separate plans so internal files can continue backing up.

Each of these commands previews a different choice.

```sh
sietch drive /media/camera --plan photos
sietch drive /media/camera --plan docs --split camera
sietch drive /media/archive --destination usb
```

Use the first for a plan dedicated to the drive. The second moves the
drive's coverage from a mixed plan to a separate plan with the same schedule
and retention. Old versions stay in the original plan. Review the next run
if Sietch holds it. The third enrolls a local backup destination.
Check the UUID and affected files, then repeat the chosen command with
`--confirm` and the revision Sietch printed.

An enrolled drive that is away can leave work waiting. Reconnect it at
the enrolled location. A different filesystem at that path is an error.
Enrollment does not clear earlier warnings or convert a failed backup into
a success.
