# Onboarding and plugins

Part of [Direction](../direction.md).

## Intended end state

### Download to verified backup (Linux first)

The person setting up a household is technically capable, so onboarding eliminates tedious busywork while keeping every system action visible and debuggable. Every UI step has a matching CLI command on the same protocol.

- **Standard CLI and menu launch:** bare `sietch` prints help like standard CLIs. Installing on Linux sets up systemd user units, an application menu entry, and enables and starts the daemon (leaving `loginctl enable-linger` at the system default). Clicking **Sietch** from the launcher or running `sietch ui` starts what needs to start and opens the web UI straight to setup on an unconfigured computer.
- **Full setup in one flow:** first-run setup guides the user through choosing secret providers, configuring a destination, adding a first plan, reviewing a recovery summary, and running a verified first backup. Joining another computer reuses the same secret-provider and destination verification steps for the invite's references.
- **Diagnostics everywhere:** `sietch doctor`, daemon log commands, and an expandable debug log with a copyable redacted report in the UI show exact commands, endpoints, exit or HTTP codes, full stderr or response errors, timings, and resolved secret byte lengths — never secret values ([PDR-0002](../decisions/pdr/0002-secret-store-control-and-redacted-diagnostics.md)).

### Native OS credential store and multiple password managers

- **Native foundation:** the OS credential store (`systemd-creds --user` on Linux; native keychains later) stays built in, never a plugin. It seals plugin bootstrap secrets (such as a 1Password service account token) and optional local secrets at runtime without systemd unit hacks or plaintext files.
- **User-controlled placement:** users can configure multiple password managers (for example 1Password and Bitwarden alongside the OS store), pick a default store, and choose per secret where each credential lives.
- **Read-only and writable providers:** password-manager providers default to read-only so a backup daemon holds minimum privilege. Onboarding handles both modes smoothly: automatic saving for writable providers, and one-time display with copy and live exact-match verification for read-only providers.
- **Recovery clarity:** before setup finishes, sietch summarizes where every recovery-critical secret lives (grouped by provider) and flags any secret stored only on this computer, distinguishing replaceable machine-local logins from recovery-critical passwords.

### One self-onboarding plugin model

Shipped plugins (`1password`, `gdrive`, `b2`, `ntfy`, and `local` if WASM throughput keeps up) and third-party plugins (from pinned git URLs or local development folders) run through one WASM component host with explicit capability grants (`http`, `command`, `secrets`, `files`, `sign-in`, `log`, `kv`).

Every `secret-provider` and `storage` plugin carries the same onboarding contract:
- an embedded Markdown setup guide rendered inline in the UI and printable in the CLI (for example `docs/google-drive.md` for `gdrive`; sietch never ships a shared Google OAuth client, per [PDR-0001](../decisions/pdr/0001-user-owned-google-oauth-client.md));
- declared prerequisites checked on the daemon's `PATH` (such as `op` or `bw`);
- declarative settings and bootstrap-secret fields;
- live health, reference, and add-only verification;
- optional in-flow browser and CLI sign-in;
- host-captured redacted diagnostics across every capability call.

Shipped plugins enable inline during setup with a concise grant confirmation; third-party plugins show their full manifest and require explicit consent before running or accepting new capabilities on update.

## Boundaries and tensions

- **Linux first:** systemd user services, `.desktop` menu integration, and `systemd-creds --user` are Linux-scoped now; the model stays portable above `sietch-os` for macOS and Windows later.
- **Opaque external CLIs:** password managers without HTTP APIs need the `command` capability (`op`, `bw`), which is opaque to the host; consent screens state this clearly.

## Open questions

- **Non-systemd Linux and older `systemd-creds`:** whether to add a secondary native Linux backend (such as Secret Service) later, or keep `env://` and `file://` as the fallback when `systemd-creds --user` is unavailable.
