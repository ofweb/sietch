# ADR-0012: Google Drive as a destination

Status: Accepted

## Context

Google Drive provides terabytes of inexpensive off-site storage, but differs sharply from object stores: files are identified by ID, names can repeat within a folder, large uploads need resumable sessions, and accounts face a ~750 GB daily upload cap. OpenDAL's `gdrive` backend hardcoded Google URLs (preventing fake-server testing), uploaded files in single requests, and targeted the overly broad full `drive` scope rather than `drive.file`.

## Decision

1. **Dedicated Drive v3 storage client:** implement `DriveStorage` directly in `sietch-repo` using blocking HTTP (`ureq`) with overridable endpoints (`SIETCH_TEST_GDRIVE_URL`) for fake-server tests; migrate it into a shipped WASM `gdrive` storage plugin once the plugin host lands ([ADR-0008](0008-storage-providers-as-plugins.md)).
2. **Drive folder layout:** keep all backups inside one My Drive folder (`folder`, default `sietch`) using the standard `<device>/` and `sietch/<device>/` layout ([ADR-0011](0011-devices-and-read-keys.md)). Resolve concurrent folder creation by keeping the oldest and trashing duplicates; on file writes, upload the new file before trashing older copies of the same name.
3. **Resumable chunked uploads and 128 MiB packs:** upload files in 8 MiB resumable chunks, resuming from Drive's acknowledged offset on transient errors. Use 128 MiB data packs on Drive to cut file count and listing overhead.
4. **Trash instead of hard delete:** removals move files to Drive's 30-day trash so accidental cleanup or misuse remains recoverable for 30 days.
5. **Backoff and daily-limit handling:** retry 429, 5xx, and rate-limit responses with exponential backoff (seven attempts from 1 s). Surface exhausted rate/daily limits clearly so the next scheduled run resumes from already-indexed packs; fail immediately on `storageQuotaExceeded`.
6. **Least-privilege OAuth (`drive.file` only):** sign-in uses loopback `127.0.0.1` OAuth with PKCE (S256), `access_type=offline`, and refuses grants lacking `drive.file`. Refresh tokens are referenced as secrets, never stored plaintext in config.
7. **User-owned OAuth client only:** each household brings its own published Desktop OAuth client (`client_id` and `client_secret` reference); sietch will not ship a shared OAuth client ([PDR-0001](../pdr/0001-user-owned-google-oauth-client.md)), and onboarding embeds `docs/google-drive.md`.

## Rationale

A focused Drive v3 client gives resumable uploads, testable fake-server coverage, 128 MiB pack efficiency, and strict `drive.file` isolation without OpenDAL bloat or central OAuth quota risk.

## Scope

Applies to `gdrive` storage in `sietch-repo`, `gdrive` sign-in, and the future shipped `gdrive` plugin.

## Consequences

- Drive lacks add-only credentials, so it does not defend against ransomware beyond Drive's 30-day trash window.
- Plain `restic` reaches Drive backups through rclone or a downloaded copy using `sietch dest password`.
- Unverified Google Cloud projects left in "Testing" expire refresh tokens after seven days; `docs/google-drive.md` instructs publishing ("In production").

## Related records

- [PDR-0001: User-owned Google OAuth client](../pdr/0001-user-owned-google-oauth-client.md)
- [ADR-0008: Every destination is a storage plugin](0008-storage-providers-as-plugins.md)
- [B-0003: Guided destination onboarding](../../features/B-0003/brief.md)
