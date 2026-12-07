# 0014: Browsing runs, comparing, downloading and restoring in place

- Status: accepted
- Date: 2026-12-07

## Context

M7 lets the family get files back:
- from any device, with that device off;
- as any run had them;
- onto this computer, or as a download from the web UI.

The catalog (M4) already records each file's versions as ranges of runs.
rustic can read any snapshot that a device has a read key for (M5). What
was missing:
- a way to name "the folder as run N had it";
- a way to say what changed between two runs;
- a way to send a file or folder without staging it on disk;
- a restore that is allowed to write over what's there.

## Decision

1. **Runs are the unit of time.**
   - `sietch runs` lists a device's runs, newest first. It can be limited to
     one plan.
   - `sietch ls --run N` lists a folder as run N had it, from the catalog
     alone. A version is in run N when `since_run <= N < until_run` and
     belongs to N's plan.
   - Runs are numbered per device across plans, so a run number names one
     plan's run.
2. **Compare is two runs of one plan.**
   - `sietch compare <path> --from A --to B` lists the files below `path`:
     added, removed, or changed.
   - "Changed" means a different version. Two runs have the same version
     when it has the same `since_run`, which needs no content hashes.
   - A folder that is present on both sides isn't listed. Its files say
     what changed.
   - The merge is a pure function in `sietch-catalog`.
   - Runs of different plans aren't compared. They cover different
     folders, so their differences would mostly be noise.
3. **Dump streams.**
   - `sietch dump <snapshot> <path> -o <file>` writes a file as it is, or a
     folder as zip (the default) or tar.
   - The archive's entries sit under the folder's own name.
   - Files are read in place with rustic's `read_file_at`. Zip uses data
     descriptors (`ZipWriter::new_stream`), so nothing is held whole in
     memory or staged on disk.
   - The CLI's output goes to `.<name>.sietch-partial` and is renamed when
     complete. A failed dump leaves nothing behind.
   - Dump runs in the daemon, like a restore, because only the daemon holds
     secret references and read keys. It isn't a queued job: it's
     interactive, and it's over when the reader stops.
4. **`GET /api/download` streams to the browser.**
   - It takes `snapshot`, `path`, `format`, `device` and `destination`.
   - Its body is fed from the dump through a bounded channel (256 KiB
     chunks), so a slow browser slows the reader.
   - A plain link can't carry an `Origin` header. Instead of Origin, the
     route requires `Sec-Fetch-Site` to be `same-origin` or `none`, plus
     the Host check and the cookie.
   - Errors found before the first byte are a 422 with the reason. An
     error after that cuts the download short.
5. **Restore in place needs saying so.**
   - `sietch restore --in-place` restores to `/` with `overwrite`.
   - It needs paths, so it never writes a whole snapshot over the system.
   - It asks on a terminal, and otherwise needs `--yes`.
   - The UI asks with a warning in its dialog.
   - A restore without `overwrite` still refuses a folder that isn't empty.

## Consequences

- Browsing, history and compare don't touch the destination, so they're
  instant and work offline. Only download and restore read it.
- Comparing by version identity can't tell that a file was rewritten with
  the same contents. That counts as changed, which is what the catalog
  recorded.
- Downloads hold a daemon thread while they stream. That's fine for one
  family. Many concurrent downloads would want a limit.
