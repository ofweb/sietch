# Linux daemon bootstrap, desktop menu entry, and diagnostics

Status: Ready
Feature ID: B-0001

## Goal

Let a technically capable Linux user go from an installed `sietch` binary to a running background daemon and open web UI in one step—from the application menu or CLI—while preserving standard CLI behaviour and surfacing clear redacted diagnostics whenever anything fails.

## Stories and acceptance

### S1: Standard CLI help and one-step Linux install

Story: A Linux user installs `sietch` and runs `sietch` or `sietch daemon install`, expecting standard CLI help from bare `sietch` and a working service plus application menu entry after install.

Acceptance:

- Running bare `sietch` prints CLI help and never installs units, starts services, or opens a browser.
- Running `sietch daemon install` writes `sietch.socket` and `sietch.service`, installs `sietch.desktop` and the Sietch SVG icon into user XDG application and icon folders, and runs `systemctl --user daemon-reload` and `systemctl --user enable --now sietch.socket sietch.service` while printing each command and its output.
- Passing `--no-start` to `sietch daemon install` writes the unit and desktop files without reloading, enabling, or starting systemd services.
- `sietch daemon install` does not change `loginctl enable-linger`, keeping the system default.
- `sietch daemon` supports `start`, `stop`, `restart`, `status`, `logs`, `install`, and `run`, with `logs` showing recent daemon journal output.

### S2: Launching from the application menu or `sietch ui`

Story: A Linux user clicks **Sietch** in their desktop launcher or runs `sietch ui`, expecting the daemon to be running and the browser to open directly to first-run setup when unconfigured or Overview when already set up.

Acceptance:

- When the daemon is running, `sietch ui` opens the signed-in browser directly to `/setup` if this computer has no destinations and no plans, or to `/` otherwise; `--no-browser` or an environment without `DISPLAY`/`WAYLAND_DISPLAY` prints the one-time URL instead.
- When `sietch ui` runs in an interactive terminal and the daemon is not running on a systemd Linux host:
  - if no units exist, it lists the exact install and enable steps and prompts `[Y/n]` (default Yes; `--yes` skips prompting);
  - if units exist and the service is stopped, it offers to start the socket and service;
  - if units exist and the service is in `failed` state, it does not silently overwrite units, prints service status plus recent journal lines, and offers to restart or exit;
  - if unit `ExecStart` points to a different binary path than the running `sietch`, it reports the mismatch and offers to update the unit, reload, and restart.
- When stdin is non-interactive and `--yes` is not passed, `sietch ui` never hangs on a prompt and prints the detected state plus exact commands to run.
- Clicking **Sietch** in the application menu runs `sietch ui --yes`; if daemon startup fails with no terminal attached, sietch sends a desktop notification stating the failure and pointing to `sietch doctor` and `sietch daemon logs`.
- On non-systemd Linux, `sietch ui` reports the `systemctl` error clearly and shows how to run `sietch daemon run` directly.
- When custom paths are set (`--config`, `SIETCH_CONFIG_DIR`, `SIETCH_HOME`, or sandbox runs), `sietch ui` never modifies `~/.config/systemd/user/` or `~/.local/share/applications/` and reports only that no daemon answers at the custom socket.

### S3: System health and redacted diagnostics (`sietch doctor` and UI)

Story: A user troubleshooting setup or a broken service runs `sietch doctor` or opens Diagnostics in the web UI to inspect system state and copy a safe diagnostic report.

Acceptance:

- Both `sietch doctor` (text, `--json`, and copyable Markdown) and the UI Diagnostics panel report: binary path and version, daemon reachability and uptime, systemd unit state, `ExecStart` and `.desktop` path alignment, `linger` status (`yes`/`no`) with a note on logged-out backups, config path and validity, `systemd-creds --user` readiness (TPM2+host, host-key only, or unavailable with stderr), and required external tools on the daemon's `PATH`.
- The UI provides a one-click **Copy diagnostics** action.

## Feature-wide constraints and acceptance

- Every CLI action in this feature preserves one-protocol CLI/UI parity for daemon-backed checks and never exposes secret values in output, logs, notifications, or copied diagnostics.

## Scope

- Linux systemd user unit installation and lifecycle commands (`sietch daemon`).
- Linux XDG desktop entry and icon installation (`sietch.desktop`, SVG icon).
- `sietch ui` daemon bootstrap, `/setup` first-run routing, and desktop failure notification.
- `sietch doctor` and UI Diagnostics panel with redacted copyable output.

## Non-goals

- macOS `launchd`, Windows services, or distro packaging formats (covered in [B-0005](../../backlog.md#b-0005-macos-and-windows-support)).
- Secret provider configuration or Google Drive setup (covered in [B-0002](../B-0002/brief.md) and [B-0003](../B-0003/brief.md)).
- Changing system `loginctl enable-linger` automatically.

## Related records

- [Onboarding and plugins](../../direction/onboarding-and-plugins.md)
- [PDR-0002: Secret store control and redacted diagnostics](../../decisions/pdr/0002-secret-store-control-and-redacted-diagnostics.md)
- [B-0002: Native OS credential store and secret-provider onboarding](../B-0002/brief.md)

## Open questions and assumptions

- Whether `sietch open` should be added as a CLI alias for `sietch ui` remains optional and reversible.
