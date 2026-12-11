# WASM plugin host, Backblaze B2 add-only storage, and third-party plugins

Status: Ready
Feature ID: B-0004

## Goal

Run shipped and third-party storage, password-manager, and notification plugins through one sandboxed WASM plugin host with explicit capability grants, deliver Backblaze B2 with add-only ransomware protection, migrate 1Password, Google Drive, and ntfy into shipped plugins without breaking existing configs, and let every plugin participate in the same onboarding and redacted diagnostic experience.

## Stories and acceptance

### S1: Shipped plugins and zero-breakage migration

Story: A user enables shipped plugins during setup or upgrades an existing sietch configuration, expecting smooth one-click grant confirmation and unbroken existing destinations and secrets.

Acceptance:

- `1password`, `gdrive`, `b2`, and `ntfy` run as shipped WASM plugins embedded in the `sietch` binary through the same host contract as third-party plugins (`local` moves only if measured throughput keeps up).
- Existing `sietch.toml` files using `plugin = "gdrive"`, `plugin = "local"`, or `op://` secret references continue to work with no manual config migration.
- Selecting a shipped plugin inside `/setup` (for example 1Password in Step 1 or Google Drive / B2 in Step 2) displays a brief inline summary of the capabilities it needs and enables it with a single **Enable & continue** confirmation that records the explicit grants in config.
- Shipped plugins can be disabled in config or UI without removing them from the binary.

### S2: Installing, consenting to, and updating third-party plugins

Story: A user installs a third-party password-manager or storage plugin (such as Bitwarden or S3) from a pinned git URL or local folder, reviews its requested capabilities before it runs, and uses it in onboarding just like a shipped plugin.

Acceptance:

- Users can install plugins from a pinned git URL (`git+https://...#<tag-or-commit>`) or develop locally (`sietch plugin dev <dir>`) from the **Plugins** page, inline from **Secrets** or **Destinations**, or via CLI (`sietch plugin install|ls|enable|disable|update|rm|guide|dev`).
- Before any third-party plugin executes, sietch shows its manifest: identity, kind (`secret-provider`, `storage`, `notifier`, ...), required CLI prerequisites, and every requested capability (`http` hosts, `command` binaries, `secrets` refs, `files`, `sign-in`) with the plugin's stated reason, waiting for explicit user approval.
- Once enabled, a third-party `secret-provider` or `storage` plugin renders its embedded Markdown setup guide, prerequisite checks, settings and bootstrap-secret fields, live health/reference tests, and optional sign-in through the exact same UI and CLI onboarding flows as shipped plugins.
- Plugin updates never run automatically; updating a plugin that requests any new capability blocks execution until the user explicitly approves the expanded grant.

### S3: Backblaze B2 onboarding and add-only ransomware protection

Story: A user sets up Backblaze B2 as an off-site destination using a per-device key without `deleteFiles`, verifying add-only protection during onboarding and ongoing checks.

Acceptance:

- Setting up a B2 destination displays its embedded Markdown guide covering bucket creation, lifecycle rules for hidden versions, and per-device application keys without `deleteFiles`.
- Users configure bucket, prefix, key ID, and an application-key secret reference from any configured secret provider with live verification.
- During setup and `dest check`, the B2 plugin inspects the key's permissions and clearly reports **Add-only (protected against ransomware)** when `deleteFiles` is absent, or shows a non-blocking warning when the device's key can permanently delete backups.
- With an add-only key (`writeFiles`, no `deleteFiles`) and a bucket lifecycle rule, backups and cleanup succeed by hiding obsolete versions while B2 blocks the device from permanently deleting history before the lifecycle window expires.

### S4: Capability enforcement and host-captured redacted diagnostics

Story: A plugin attempts an ungranted network host, command, or secret reference—or fails during setup or a scheduled job—and the user immediately sees why without leaking secrets.

Acceptance:

- Any plugin call to an ungranted HTTP host, external binary, folder, or secret reference is blocked by the host before execution and fails with an explicit capability-denial message.
- Denials or plugin failures during background jobs raise an Inbox alert; during setup or checks, they appear inline.
- Every host-mediated `command`, `http`, and `sign-in` call automatically captures execution details (command or URL, exit or HTTP status, stderr or error body, timing, resolved secret byte length) with resolved secret values scrubbed, feeding the UI **Debug log**, **Copy diagnostics**, and CLI `--verbose` output for every plugin uniformly.

## Feature-wide constraints and acceptance

- Plugins run in isolated instances with memory and execution time limits and hold zero capabilities by default.
- Every plugin management and setup action has full CLI parity on the shared daemon protocol.

## Scope

- WASM component plugin host, manifest and capability-grant model, plugin SDK/template/test host, and `sietch plugin` CLI + UI management.
- `storage` world (B2 with add-only keys, `gdrive` migrated, `local` measured), `secret-provider` world (`1password` migrated, third-party password managers supported), and `notifier` world (`ntfy` migrated).
- Self-onboarding plugin contract (embedded guides, prerequisites, schema, live tests, `sign-in`) and host-captured redacted diagnostics.

## Non-goals

- Automatic background plugin updates or a central plugin marketplace.
- Photo ingest (`ingest` world) and `rclone` storage plugin (tracked in [B-0009](../../backlog.md#b-0009-additional-storage-and-notification-plugins) and [B-0011](../../backlog.md#b-0011-cloud-photo-ingest-plugins)).
- macOS and Windows OS keychain integration (tracked in [B-0005](../../backlog.md#b-0005-macos-and-windows-support)).

## Related records

- [Onboarding and plugins](../../direction/onboarding-and-plugins.md)
- [PDR-0001: User-owned Google OAuth client](../../decisions/pdr/0001-user-owned-google-oauth-client.md)
- [PDR-0002: Secret store control and redacted diagnostics](../../decisions/pdr/0002-secret-store-control-and-redacted-diagnostics.md)
- [B-0002: Native OS credential store and secret-provider onboarding](../B-0002/brief.md)
- [B-0003: Guided destination onboarding](../B-0003/brief.md)
- [ADR-0008: Every destination is a storage plugin](../../decisions/adr/0008-storage-providers-as-plugins.md)
- [ADR-0018: Use secrecy for all in-memory secrets](../../decisions/adr/0018-secrecy-for-all-secrets.md)
