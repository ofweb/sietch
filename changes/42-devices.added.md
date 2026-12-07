Added `sietch devices`, listing the devices this one is paired with, through
which device each is trusted and when each was last heard from, and
`sietch devices rm <device>` for a lost or stolen computer: every device
deletes its read keys, and its later records are ignored. Records from a
device that isn't paired are ignored too, and `sietch sync` says so.
