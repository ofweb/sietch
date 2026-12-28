# Choosing backups and recovering a computer

Part of [Direction](../direction.md). This is a proposal for work after
[0.1](https://github.com/ofweb/sietch/commit/5bb87d6bdded827c860e47cb6ecf6d70e08e49d6).
It describes the experience to build. Existing installations keep their
configuration, rule order and history.

## Two tasks to design around

- **Back up one app before making a change.** Someone looking for Silt should
  find its conversations, attachments and preferences without knowing which
  plan owns them. Show exactly what a click will copy.
- **Recover after a reinstall.** Starting on a clean computer, find a previous
  backup and recover selected files to a different folder without depending
  on the original laptop or overwriting fresh settings.

Today the Overview can run a local plan, Rules can preview selections and
explain paths, and Files can restore a version into a new folder. Bring these
actions together and make their scope clear.

## Plans and the Overview

Call a saved plan a **backup** in everyday controls. Use the same name in
search, status, history and restore. Give something its own plan when someone
would run, check or recover it independently, or when it needs separate
preparation, timing, storage or retention. Keep related preferences together.

Search by app, path, rule and plan. If Silt belongs to Settings, show
**Back up all Settings** and explain the other files it covers. Offer to
split Silt into its own plan after reviewing affected paths. Keep older
copies discoverable under Settings. Once separate, **Back up Silt now**
must leave the Settings schedule and last success alone.

Default to [All devices](household.md#see-the-whole-household). Choose the
source computer before creating a backup or editing rules. Label each
remote backup with its device, last contact and
available actions. Show problems, changes and active transfers above a compact
list of backups. Keep queued reasons, progress, failure and retry close to
the action. Counts and filters must cover the same devices. Let people
collapse groups, run a group and see each plan's outcome. Archiving hides
finished projects while preserving access to restore and retention details.

Each backup opens to **Overview**, **Files & rules**, **History** and
**Settings**. Show destination, timing, last successful copy and latest scan.
Keep activity, destinations, devices and advanced configuration accessible.

## Browse the local files

Review and edit selections on the named source computer, even when managing
it remotely. Switch between **This plan** and **All plans on this device**. In the computer view list every plan
selecting the path. Keep local browsing distinct from browsing saved versions.

Use a subtle background across each row. Pair it with a text label and icon
that remain readable with keyboard focus, in both themes and without colour.

| Row tint | Selection label | Meaning |
| --- | --- | --- |
| Green | Included | Selected by the current plan |
| Red | Excluded | A matching exclusion wins |
| Yellow | Mixed | Known descendants have different selections |
| Blue | Other plan | Selected only elsewhere. Name the plans |
| Neutral | Unselected | No selection covers the path |
| Orange | Unknown | Access or scan limits prevent a decision |

If an excluded file is covered elsewhere, keep the exclusion reason and show
the other plans too. Show incomplete scans explicitly. An unvisited folder
cannot be declared fully included from a sample of its children.

**Selection and recovery are separate facts.** An included file can say
“Never backed up” or “Modified locally” in the copy status column. An excluded
file may still have a recoverable older version. Link to it.

Open a row to see matching [rules](../../docs/rules.md) in order, parent
folder matches, source file and line, deciding action and final plan routes.
Filtering must preserve evaluation order. The last matching action wins
and routing can change separately. Exclusions can affect several plans.

Allow keyboard selection, folder inclusion, child exceptions, re-inclusion,
adding another plan, creating a plan and backing up once. Stage edits and
preview actual changes across every affected plan before saving. Keep the
advanced editor, path explanation, tests and undo. Require clear review
before overriding sensitive exclusions.

## Local changes and one-off copies

Compare a complete scan with the most recent comparable successful copy
for that device, selection and destination. Show both timestamps, estimated
bytes and paths added, modified, removed locally, newly excluded or unreadable.
Offer **View changes**, **Rescan** and **Back up now**. Start with manual
scans. A watcher can later signal possible changes. Missed events, inaccessible
folders and incomplete scans must never yield a false “Up to date”.

**Back up something** accepts files, folders or a drive. Choose a destination,
then **Just once** or **Keep backing this up**. Preview scope, exclusions,
size and retention. Keep completed one-offs in History and Restore without
a recurring job. A partial run must never replace a complete plan baseline
or make omitted files look deleted.

Remember a removable source by stable volume identity and relative path.
After a successful copy, disconnection is normal. Offer **Ask to rescan when
this drive returns**. On a match, offer Rescan, Later or Forget reminder.
Confirm ambiguous matches. Check again before reading. A missing mount is
never an empty directory. Preserve interruption errors and the last good
copy if a drive disappears mid-run.

## Recovery after a reinstall

Offer **Restore an existing computer** at first launch alongside new setup
and joining a household. Identify the source device, destination and recovery
point. Select plans, folders or individual versions. Show the actual date
per plan when a group spans several runs.

Choose the [target computer](household.md#access-a-version-anywhere) independently
of the source and the computer running the UI. Default to a new folder. Also allow original paths or a mapping from old to
new locations. Preview final paths, conflicts, download size and required
space. Require explicit overwrite choices and report skipped or failed files.
Let people check the recovered files before enabling new schedules.

Before a wipe, identify secrets available off-device, machine-bound logins
that must be recreated and recovery material available only on the old
computer. Include provider prerequisites such as the original OAuth client
for [Drive](../../docs/google-drive.md). Keep secrets out of reports.
A readiness check should include a real restore on a clean installation.
Show what was tested and when. A successful upload alone cannot prove recovery.

## Human and AI review

Give an agent the same review as a person. Document when to split a plan,
how to name rules by purpose and how to test both included and excluded
examples. Flag duplicate patterns and overrides. Show before and after paths,
affected plans and unavailable sources. Preserve encryption and secret
references. Keep local file listings private by default.

For an app with an exported database, distinguish export time from backup
time. Report unknown freshness explicitly. Test that the export and its
attachments are included, credentials stay out and the recovered data opens.
Do not assume copying the export refreshes it.

## Delivery and acceptance

1. **Recovery first.** From a clean setup, restore selected files to another
   folder, verify contents and leave a conflicting local file untouched.
2. **Plans and browser.** Find Silt, explain an exclusion, preview a split
   and run Silt alone. Verify mixed and unknown rows without colour. Test
   empty, loading, failed and populated views at laptop and phone widths.
3. **Changes and one-offs.** Change a selected file and rescan. Confirm its
   status changes while its tint stays green. Reconnect the original drive
   at another path and a different drive at the old path. Only the original
   should prompt. Restore a completed one-off after disconnection.
4. **Shared defaults and agent guidance.** Decide whether groups own defaults,
   how overrides work and how to migrate without changing effective routes.
   Specify safe export preparation and recovery when no paired device survives.
   Keep the daemon protocol and CLI in step with the UI.

Useful precedents include [borgmatic's per-application backups](https://torsion.org/borgmatic/how-to/make-per-application-backups/),
[resticprofile groups](https://creativeprojects.github.io/resticprofile/reference/groups/index.html)
and [Carbon Copy Cloner's volume triggers](https://support.bombich.com/hc/en-us/articles/20686389397015#remounted).
