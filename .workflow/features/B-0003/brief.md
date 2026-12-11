# Guided destination onboarding, Google Drive sign-in, and recovery summary

Status: Ready
Feature ID: B-0003

## Goal

Replace the broken Google Drive add-and-fail loop with a guided UI and CLI destination onboarding flow that embeds `docs/google-drive.md`, verifies secrets before repository creation, runs OAuth sign-in inside the flow, respects read-only and writable secret providers, supports joining a second computer, and finishes with a clear recovery summary.

## Stories and acceptance

### S1: Guided Google Drive setup with embedded docs and live checks

Story: A user adds a Google Drive destination in `/setup` or `/destinations` (or via CLI), using the inline OAuth guide and verifying client credentials before creating the repository.

Acceptance:

- The Google Drive setup screen embeds `docs/google-drive.md` directly inside a collapsible or side panel (single source of truth); the CLI exposes the same guide via `sietch dest guide gdrive`.
- Users can either enter `client_id` and a `client_secret` secret reference (from any configured provider, pre-suggesting the default provider) or import Google's downloaded `client_secret_*.json` to pre-fill `client_id` and store or copy-verify `client_secret`.
- Each secret reference field includes a live **Test** action showing resolved byte length and an expandable redacted debug log on success or failure.
- Adding a Google Drive destination does not run `dest_init` before a valid token reference is configured and verified.

### S2: In-flow Google OAuth sign-in for read-only and writable secret stores

Story: A user signs in to Google Drive directly inside the UI or CLI setup flow and stores the newly issued refresh token according to their chosen secret provider.

Acceptance:

- Clicking **Sign in with Google** starts a loopback `127.0.0.1` OAuth session through the daemon, opens the Google authorization URL in a new browser tab, and displays the URL as a fallback if pop-ups are blocked or another browser profile is needed.
- After the user grants `drive.file` access, the loopback callback finishes cleanly ("Signed in — you can close this tab") and the UI advances automatically.
- Users who already have a refresh token reference can skip browser sign-in and verify their existing reference directly.
- When the user stores a newly generated secret (a Google Drive refresh token or a newly generated repository password) in a **writable** store (OS credential store or a password manager with write opt-in), sietch saves it in one click, writes only its reference to `sietch.toml`, and wipes the in-memory value.
- When the user stores a newly generated secret in a **read-only** password manager (such as a read-only 1Password service account), sietch holds it briefly in memory only (cleared after verification or after 10 minutes), shows it once masked with a **Copy** button, takes the user's secret reference, resolves it through the daemon, and checks for an **exact match**—reporting missing reads, permission errors, or mismatches immediately before proceeding.
- Users can update a destination's secret references or re-sign in later from the Destinations page or via `sietch dest set <dest>` and `sietch dest sign-in <dest>` (which runs through the daemon's secret providers; `--raw` prints the token alone for scripting) without hand-editing `sietch.toml`.

### S3: Repository password choice, recovery summary, and first backup

Story: A user chooses how their repository password is stored, completes their first plan, reviews where recovery-critical secrets live, and runs their first backup.

Acceptance:

- When adding any destination, the user explicitly chooses between storing the repository password in a configured password manager (using an existing reference or clicking **Generate strong password**, using the same writable-save or read-only copy-and-verify flow) or deriving it from `device.key`.
- After adding a plan, the final step of `/setup` displays a **Recovery summary** grouping recovery-critical secrets (repository passwords, Google OAuth client ID and secret) by provider: off-machine password managers show as safe, secrets kept only on this computer (`device.key` or OS credential store) are clearly flagged with a one-click copy or save action, and machine-local logins are marked replaceable.
- Clicking **Back up now** starts the first backup, shows live progress, and exposes an expandable redacted debug log if initialization or the first backup fails.

### S4: Joining another computer with invite secret checks

Story: A user launches sietch on a second computer and chooses **Join my other computers**, expecting guided handling of secret providers referenced by the invite.

Acceptance:

- After pasting an invite in `/setup` (or running `sietch join`), sietch inspects the secret schemes referenced by the invite's destinations.
- If a required secret provider (such as 1Password for `op://`) is not configured yet on this computer, setup walks the user through connecting it—or overriding a destination's secret with a local OS credential or fresh Google sign-in—and verifies each destination reference live before finishing.

## Feature-wide constraints and acceptance

- Every network or external error during OAuth sign-in, token verification, `dest init`, and first backup exposes an expandable redacted debug log and **Copy diagnostics** without leaking secret values.
- Sietch never writes plaintext OAuth tokens, client secrets, or repository passwords to disk or `sietch.toml`.

## Scope

- Embedded `docs/google-drive.md` guide, optional Google OAuth JSON import, and live field testing in UI and CLI.
- In-flow browser and CLI Google OAuth sign-in, writable auto-save and read-only copy-and-exact-match verification, and `sietch dest set` / re-sign-in.
- Explicit repository password choice (with generator), `/setup` Recovery summary, and secret-aware Join flow.

## Non-goals

- Shipping a shared sietch Google OAuth client (ruled out by [PDR-0001](../../decisions/pdr/0001-user-owned-google-oauth-client.md)).
- Remote Google Drive sign-in for another computer over Tailscale.
- Backblaze B2 or third-party storage plugins (covered in [B-0004](../B-0004/brief.md)).

## Related records

- [Onboarding and plugins](../../direction/onboarding-and-plugins.md)
- [PDR-0001: User-owned Google OAuth client](../../decisions/pdr/0001-user-owned-google-oauth-client.md)
- [PDR-0002: Secret store control and redacted diagnostics](../../decisions/pdr/0002-secret-store-control-and-redacted-diagnostics.md)
- [B-0002: Native OS credential store and secret-provider onboarding](../B-0002/brief.md)
- [B-0004: WASM plugin host, B2, and third-party plugins](../B-0004/brief.md)
- [ADR-0018: Use secrecy for all in-memory secrets](../../decisions/adr/0018-secrecy-for-all-secrets.md)
