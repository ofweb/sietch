# PDR-0002: Secret store control and redacted diagnostics

Status: Accepted

## Context

Every password-manager integration needs at least one local bootstrap secret (such as a 1Password service account token), while users want full control over where backup and destination secrets live—including using multiple password managers—and rich logs when setup or external tools fail.

## Decision

1. **Native OS credential store as foundation:** the OS credential store (`systemd-creds --user` on Linux; native keychains later) stays built into the host, never a plugin. It seals plugin bootstrap tokens and optional local secrets at runtime without plaintext on disk or manual systemd unit edits.
2. **User-controlled secret placement across multiple providers:** users can configure multiple password-manager plugins alongside the OS store, set a default store, and choose per secret where each credential lives.
3. **Read-only and writable providers both first-class:** password-manager providers default to read-only. Onboarding auto-saves new secrets into writable stores and uses one-time display, copy, reference entry, and live exact-match verification for read-only providers.
4. **Host-captured redacted diagnostics everywhere:** every setup step, health check, and plugin capability call (`command`, `http`, `sign-in`) captures full execution details—program or URL, exit or HTTP status, stderr or error body, duration, and resolved secret byte length—while strictly scrubbing secret values before surfacing copyable logs in UI and CLI.

## Rationale

- Keeping the bootstrap store native lets any password-manager plugin work live from the UI or CLI without shell tricks or daemon restarts.
- Supporting read-only service accounts keeps always-on backup daemons least-privilege while exact-match verification catches copy mistakes immediately.
- Capturing diagnostics in the host guarantees consistent, safe troubleshooting across every shipped and third-party plugin.

## Scope

Applies to native secret resolution, all `secret-provider` and `storage` plugins, onboarding, `sietch doctor`, and UI/CLI error diagnostics.

## Consequences

- Onboarding must distinguish replaceable machine-local logins from recovery-critical secrets in a final recovery summary.
- Secret resolution and verification run through the daemon so CLI and UI test the exact daemon environment and `PATH`.

## Related records

- [Onboarding and plugins](../../direction/onboarding-and-plugins.md)
- [B-0001: Linux daemon bootstrap and diagnostics](../../features/B-0001/brief.md)
- [B-0002: Native OS credential store and secret-provider onboarding](../../features/B-0002/brief.md)
- [B-0003: Guided destination onboarding](../../features/B-0003/brief.md)
- [B-0004: WASM plugin host, B2, and third-party plugins](../../features/B-0004/brief.md)
- [ADR-0018: Use secrecy for all in-memory secrets](../adr/0018-secrecy-for-all-secrets.md)
