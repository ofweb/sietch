# Native OS credential store and secret-provider onboarding

Status: Ready
Feature ID: B-0002

## Goal

Give Linux users a native, runtime-accessible OS credential store (`systemd-creds --user`) for bootstrap and optional local secrets, let them configure and verify one or more password managers (starting with 1Password) in the UI and CLI without editing systemd units, and provide full redacted debug logs on every check and failure.

## Stories and acceptance

### S1: Runtime native OS credential store on Linux

Story: A Linux user stores a plugin bootstrap token or local secret through sietch so the daemon and CLI can resolve it unattended at runtime without plaintext files or systemd drop-ins.

Acceptance:

- Storing a secret in the native OS credential store seals it with `systemd-creds encrypt --user` into an encrypted credential file bound to the machine's TPM2+host key (or host key when TPM2 is absent); plaintext is never written to disk or `sietch.toml`.
- Resolving a `keychain://<name>` reference decrypts the credential live at runtime in both the daemon and CLI without restarting `sietch.service` or modifying systemd units.
- Existing `systemd-creds://<name>` references for unit-injected credentials remain supported.
- In the UI, this store appears as **"This computer's credential store"**, explaining why Linux uses `systemd-creds` so backups work unattended when logged out.
- If `systemd-creds --user` is unavailable on the host, the UI and CLI show the exact command and stderr and point to `env://` or `file://` alternatives rather than failing silently.

### S2: Onboarding and configuring multiple password managers

Story: A user sets up 1Password (and later additional password managers) in Step 1 of `/setup`, on the Secrets page, or via `sietch secrets`, controlling where secrets live and keeping their vault read-only by default.

Acceptance:

- Step 1 of `/setup` is **Secrets** (before Destination, Plan, and Review & Back up); choosing **"This computer's credential store"** advances in one click so local-folder users face no extra hurdle.
- Users can configure multiple secret providers concurrently (for example 1Password, another password-manager plugin, and the native OS credential store), pick one as the default for suggestions and new secrets, and choose any configured provider or reference scheme per secret field.
- Configuring 1Password displays an embedded Markdown setup guide explaining how to create a dedicated `sietch` vault and a read-only service account token (`ops_...`).
- Sietch checks automatically that `op` is installed and executable on the **daemon's** `PATH`, displaying the resolved path and version or an actionable error and debug log if missing.
- The user enters the service account token via a masked UI field or hidden CLI prompt / `--token-stdin` (never a CLI argument); sietch seals it into the OS credential store, writes only its reference to `sietch.toml`, and never displays the plaintext token again (offering only status, Replace, and Remove).
- Password-manager providers default to **read-only**, with an explicit opt-in toggle allowing sietch to save newly generated secrets when the user granted write access.

### S3: Live verification and redacted diagnostics through the daemon

Story: A user tests their 1Password connection and a specific `op://` reference in the UI or CLI to confirm the daemon itself can read their vault and inspect detailed logs if anything fails.

Acceptance:

- All health checks and secret reference tests execute through the daemon so CLI and UI validate the exact daemon environment, `PATH`, and credential store.
- Clicking **Test connection** (or running `sietch secrets health 1password`) authenticates via `op` (`op vault list --format=json`), works even when the vault is empty, lists the exact vaults the service account can access so the user can pick a default vault and spot over-broad access, and confirms health.
- Users can test any secret reference (for example `op://sietch/google-drive/client-secret`) in the UI or via `sietch secrets test <ref>`, seeing success with resolved byte length and timing (for example `Resolved (35 bytes)`) without ever showing the secret value.
- Both succeeding and failing checks expose an expandable **Debug log** in the UI (and `--verbose` in CLI) plus **Copy diagnostics**, showing program/args, env metadata with redacted byte lengths, exit code, duration, and full stderr with any resolved secret values scrubbed.
- CLI parity includes `sietch secrets ls`, `sietch secrets setup <provider>`, `sietch secrets health [provider]`, `sietch secrets test <ref>`, and `sietch secrets rm <name>`.

## Feature-wide constraints and acceptance

- Secret values never appear in `sietch.toml`, API responses after initial submission, UI logs, CLI output, or copied diagnostic bundles.
- Secret resolution and provider setup use the shared daemon protocol so UI and CLI stay in parity.

## Scope

- Linux `systemd-creds --user` runtime credential sealing and resolution (`keychain://`).
- Step 1 (**Secrets**) in `/setup`, a **Secrets** management page, and `sietch secrets` CLI commands.
- Multi-provider configuration, default-store choice, read-only default with write opt-in, 1Password guide/prerequisite/vault-list health check, reference tester, and redacted debug logs.

## Non-goals

- macOS Keychain and Windows Credential Manager backends (covered in [B-0005](../../backlog.md#b-0005-macos-and-windows-support)).
- WASM plugin host runtime and third-party plugin installation (covered in [B-0004](../B-0004/brief.md)).
- Destination onboarding and Google Drive OAuth sign-in (covered in [B-0003](../B-0003/brief.md)).

## Related records

- [Onboarding and plugins](../../direction/onboarding-and-plugins.md)
- [PDR-0002: Secret store control and redacted diagnostics](../../decisions/pdr/0002-secret-store-control-and-redacted-diagnostics.md)
- [B-0001: Linux daemon bootstrap and diagnostics](../B-0001/brief.md)
- [B-0003: Guided destination onboarding](../B-0003/brief.md)
- [B-0004: WASM plugin host, B2, and third-party plugins](../B-0004/brief.md)
- [ADR-0018: Use secrecy for all in-memory secrets](../../decisions/adr/0018-secrecy-for-all-secrets.md)
