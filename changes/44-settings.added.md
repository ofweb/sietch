Settings sync between devices. Each device publishes its config files, and
the administrator can change another device's with `sietch config set
--device` or `sietch rules … --device`, even while it's off. When a file is
edited twice, the newest edit ends up on both devices.
