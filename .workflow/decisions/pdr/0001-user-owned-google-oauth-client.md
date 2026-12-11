# PDR-0001: User-owned Google OAuth client

Status: Accepted

## Context

Google Drive backups require an OAuth 2.0 client to authenticate with Drive's API under the `drive.file` scope. Earlier documentation left open whether sietch would eventually ship a shared, centrally verified Google OAuth client.

## Decision

Sietch will not ship a shared Google OAuth client. Every household creates and owns its own Desktop OAuth client in a Google Cloud project. Sietch embeds the Google Drive setup guide (`docs/google-drive.md`) directly inside onboarding and supports importing client credentials smoothly.

## Rationale

- A shared client creates a single shared Google API quota across all users and depends on ongoing Google brand verification and maintenance.
- Because `drive.file` scopes file visibility to the OAuth client that created them, a revoked or disabled central client would break API visibility for every user at once.
- Sietch's target household administrator is technically capable, and the existing guide makes creating a personal Desktop client straightforward when embedded inline.

## Scope

Applies to the built-in `gdrive` destination and the future shipped `gdrive` storage plugin across UI and CLI onboarding.

## Consequences

- Zero central infrastructure, shared quotas, or Google app-review dependencies.
- `docs/google-drive.md` remains the single source of truth, embedded directly in onboarding so UI guidance never drifts from repository documentation.
- Every paired computer in a setup shares the same household OAuth client ID and secret reference.

## Alternatives considered

- **Ship a verified default client with bring-your-own as advanced:** rejected due to shared API quota limits, central revocation risk, and verification overhead.

## Related records

- [Onboarding and plugins](../../direction/onboarding-and-plugins.md)
- [B-0003: Guided destination onboarding](../../features/B-0003/brief.md)
- [ADR-0012: Google Drive as a destination](../adr/0012-google-drive.md)
