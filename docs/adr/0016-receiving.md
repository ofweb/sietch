# 0016: Receiving: copies of other devices' files, from their backups

- Status: accepted
- Date: 2026-12-08

## Context

M8 lets a computer keep copies of another device's files: the desk's
pictures on the laptop, kept up to date, even while the desk is off. DESIGN
sketched `[[receive]]` rules and one-off copies, and left open what happens
when a copy's place holds a local file, or someone edits a copy.

Three things constrain it:
- The other device may be off, so copies come from its backups, through the
  catalog and the read key it sealed for this device (ADR 0011).
- A copy must never cost a file of this computer's own.
- Copies are already backed up where they come from. Backing them up again
  here would double the storage for nothing.

## Decision

1. **A receive is a rule in the config.**
   - `[[receive]]` has a `name`, a `from` device, a `match` and an `into`
     folder, and can be turned off with `enabled = false`.
   - The matcher is compiled for the catalog (`Matcher::for_catalog`):
     - paths are the other device's, written in full, since `~` here isn't
       its home;
     - `marker:` and `gitignored` are refused, because they need its disk.
   - It must start from exactly one folder, which `into` takes the place of.
     The folder can't be `/`.
   - Two receives may not share a folder here. Loading the config says
     which ones clash.
2. **The planner is pure.**
   - `sietch_catalog::steps(wanted, held, disk)` turns three things into
     steps:
     - what the rule wants, from the other device's current versions;
     - the copies this device holds, from `received` in `shared.db`, which
       stays local;
     - what is on disk.
   - The steps are fetch, adopt, remove, forget and "in the way".
   - Size and modification time, in seconds, say whether a file is still
     the copy that was put there.
3. **A receive never writes over what it didn't put there.**
   - **Not ours.** A file of this computer's own where a copy would go is
     left alone and reported as `not_ours`.
   - **Changed.** A copy changed here stops being a copy. It is forgotten,
     left alone and reported as `changed`. Later versions of it don't
     replace it.
   - **Adopted.** A file already there that is the wanted version
     (because it was copied before) is kept as the copy, not fetched again.
   - **Refetched.** A copy deleted here is fetched again.
   - **Removed.** A copy the rule no longer wants is deleted, with the
     folders that held only it.
   - The inbox shows what was left alone, and failures.
4. **The job restores into a staging folder, then renames.**
   - A receive job restores the wanted paths of each plan from that plan's
     latest run. They go into `<into>/.sietch-receiving`.
   - It then checks each target again, and renames the copy into place.
     The rename is on the same file system, so it's atomic.
   - Copies are made read-only.
   - The job runs in a worker like any other. It is serialized with other
     jobs on the destination it reads from: the one with the other device's
     newest run, if this device has it.
5. **The daemon keeps receives up to date by itself.**
   - A receive is queued when:
     - it has never run;
     - its rule changed (the rule's JSON is kept with its status);
     - the other device has a newer run;
     - it failed more than 15 minutes ago.
   - A receive taken out of the config, by `receive rm` or by hand, gets a
     job that deletes its copies. Then its records go.
   - `rm --keep` forgets the records first, so the copies stay, as ordinary
     files.
   - A turned-off receive keeps its copies as they are.
6. **Backups skip copies.**
   - A run drops every copy from the walk's selection.
   - Within a receive's folder, it also drops folders that hold only
     copies. A folder there stays only on the way to a file of this
     computer's own.
   - The rules aren't involved, so a broad rule like `~/**` can't pull
     copies in.
7. **One-off copies are flat restores.**
   - `sietch copy desk:/path <folder>` restores the file or folder from the
     latest run that has it.
   - The new `flat` restore option puts it in `<folder>` under its own
     name, rather than at its full path. It refuses to write over a file of
     the same name.
   - The Files page offers this as "Copy to this computer…". For a folder,
     it also offers "keep it up to date", which adds a receive.

New requests: `receive_list`, `receive_add` and `receive_remove`. Running a
receive now is `enqueue` with a `receive` job. New commands: `sietch receive
ls|add|rm|run` and `sietch copy`. New inbox items: `receive_failed` and
`receive_in_the_way`.

## Consequences

- **Works while the other device is off.** Receiving needs the other
  device's records and read key, which a sync brings. Its daemon doesn't
  need to be on.
- **Copies lag their source.** They follow the other device's backups, not
  its disk. A file it hasn't backed up yet isn't received.
- **Changing a copy keeps your change.** Someone who edits a copy keeps the
  edit, but the copy stops following the source. To follow it again, delete
  the file: the next receive fetches it.
- **The folder belongs to the receive.** Since copies are left out of
  backups, a folder of only copies takes no space in this device's
  repository. Files of its own put there are backed up as usual.
- **Some folders need the config.** A folder whose name has glob characters
  can only be received by writing the rule in the config: the CLI and the
  UI refuse it rather than escape it.
