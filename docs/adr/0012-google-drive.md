# 0012: Google Drive as a destination

- Status: accepted
- Date: 2026-12-07

## Context

Google Drive is where most of the space is: a subscription comes with
terabytes of it. It is the main off-site destination for M6, ahead of B2
and the plugin host (M12). Drive isn't an object store:

- files have ids, and names can repeat within a folder;
- folders are files;
- uploads of a large file go in resumable sessions;
- an account can upload about 750 GB a day, after which uploads are
  refused for up to a day.

Its OAuth scopes go from everything in the Drive down to `drive.file`:
only the files the app created or was given. With `drive.file`, a
broken-into sietch, or a bug, can't read or delete anything else.

rustic's backends include OpenDAL's `gdrive` service. It was the plan to
build on it, but it doesn't fit:
- it hardcodes Google's URLs, so it can't be tested against a fake server;
- it uploads each file in one request;
- it is documented for the full `drive` scope.

## Decision

1. **A storage of our own** (`sietch-repo`, `DriveStorage`) on Drive's v3
   REST API, with `ureq`, a blocking HTTP client, because the storage
   interface is blocking. It is built in until the plugin host exists, and
   becomes the `gdrive` storage plugin then (ADR 0008). The API, token and
   sign-in URLs can point at a fake server (`SIETCH_TEST_GDRIVE_URL`).
2. **Layout**: one folder in My Drive (`folder`, default `sietch`), with the
   same layout as every destination: `<device>/` for each device's
   repository and `sietch/<device>/` for its records (ADR 0011).
   - Folders are made on demand and remembered by id.
   - When two devices make the same folder at once, the oldest wins and
     the younger goes to the trash.
   - Of files with the same name, the newest counts. Writing a file
     uploads it and then trashes the older ones, so readers never see half
     of one.
3. **Uploads** go in resumable sessions, in 8 MiB chunks. A chunk Drive
   didn't take is sent again from where Drive says it stopped.
4. **Removing moves files to Drive's trash**, which Drive empties after 30
   days. A cleanup by mistake, or by a device that was broken into, can be
   undone in that time. Trashed files count against the quota until then.
5. **Retries**: 429, 5xx and rate-limit answers (`rateLimitExceeded`,
   `userRateLimitExceeded`) are retried with exponential backoff, seven
   tries from one second. Drive gives the daily upload limit the same
   reason as a rate limit, so when the tries run out the error says
   either may be the cause. The run fails, and the plan's backoff tries
   again later. rustic saves its index every five minutes during a
   backup, so packs uploaded before the limit count on the next run and
   aren't sent again. A full Drive (`storageQuotaExceeded`) fails at once.
6. **Large packs**: storage can ask for a pack size, and new repositories
   on Drive start with 128 MiB data packs instead of rustic's 32 MiB.
   Drive takes a few new files a second and lists a thousand at a time,
   so fewer files make backups and listings faster.
7. **Signing in** (`sietch dest sign-in <dest>`) runs in the CLI, where the
   browser is:
   - It uses OAuth for an installed app: a loopback redirect to a port on
     127.0.0.1, PKCE (S256), `access_type=offline`, and the `drive.file`
     scope only.
   - It prints the refresh token once, on stdout. The person keeps it in
     their password manager, and `token` in the config is a secret
     reference to it, like every other secret (sietch writes none).
   - A grant without `drive.file` is refused.
8. **The OAuth client is always the user's own**: a Desktop app client
   in their own Google Cloud project, as `client_id` and `client_secret` (a
   secret reference). `drive.file` makes files visible per client, so every
   device of a setup uses the same client. Sietch will not ship a shared OAuth
   client (amended 2026-12-11); onboarding embeds `docs/google-drive.md`
   directly.
9. **Secrets reach workers** like the repository password: the daemon
   resolves the storage's secret references, and sends them to the worker
   over its stdin.

## Consequences

- The M6 test runs the whole flow against a fake Drive (`fake-gdrive`
  feature):
  - sign-in through the browser flow;
  - a backup, then pairing a second device that restores from the first;
  - cleanup into the trash;
  - a run stopped by the daily limit, and the next one;
  - plain `restic check` of a copy of the repository.

  A smoke test against real Drive runs when `SIETCH_GDRIVE_CLIENT_ID`,
  `SIETCH_GDRIVE_CLIENT_SECRET` and `SIETCH_GDRIVE_TOKEN` are set.
- Drive has no add-only credentials: a device that can write can also
  trash. The trash makes that recoverable for 30 days, not impossible, so
  Drive is no defence against ransomware.
- Plain restic doesn't speak Drive. It reads a repository there through
  rclone (`restic -r rclone:<remote>:sietch/<device>`), with an rclone
  remote whose scope can see sietch's files. Or it reads a downloaded copy.
- A Google Cloud project in "Testing" status gives refresh tokens that
  expire after seven days. `drive.file` isn't a sensitive scope, so the
  project can be put "In production" without Google's review. The setup
  guide says so.
