# Configuration reference

Sietch reads `~/.config/sietch/sietch.toml` and any `conf.d/*.toml` files
beside it (`--config <dir>` or `SIETCH_CONFIG_DIR` to point elsewhere).
Programmatic edits go through `toml_edit` so your comments and layout survive.

Omit `retention` to keep all snapshots. If you set it, at least one count
must be above zero. A held run protects earlier snapshots until you release it.

For rules and matchers, see [docs/rules.md](rules.md). For Google Drive, see
[docs/google-drive.md](google-drive.md). For project terms, see
[.workflow/context.md](../.workflow/context.md).

```toml
# Destinations
[destination.usb]
plugin   = "local"
path     = "/run/media/me/usb/sietch"
password = "op://sietch/usb/password"

[destination.drive]
plugin        = "gdrive"
client_id     = "1234567890-abc.apps.googleusercontent.com"
client_secret = "op://sietch/google-drive/client-secret"
token         = "op://sietch/google-drive/token"
# folder      = "sietch"

# Plans on this device
[plan.drive-hourly]
destination = "drive"
schedule    = "hourly"
retention   = { hourly = 24, daily = 7, weekly = 4, monthly = 12 }
when        = { metered = false }
priority    = "normal"

[plan.usb-daily]
destination = "usb"
schedule    = "daily 03:00"
retention   = { daily = 14, weekly = 8, monthly = 24, yearly = 5 }
when        = { ac_power = true }
ping        = "op://sietch/healthchecks/usb-daily"

# Mass-change hold thresholds (defaults)
[safety]
share = 50
files = 20

# Desktop notifications (default)
[notify]
desktop = true
```
