Cleanup now applies a plan's retention only to the snapshots from its own
device. Once a setup has an administrator, only the administrator cleans up:
it cleans up every device's plans by their retention, and other devices
refuse `sietch cleanup`. `sietch cleanup <plan> --device` cleans up another
device's plan now.
