Each device publishes its config files, so `sietch config show --device` and
`sietch rules ls --device` show another device's settings, even while it's
off. They are read-only there: only the device itself changes them.
