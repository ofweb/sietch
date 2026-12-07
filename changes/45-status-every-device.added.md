Added `sietch status --device <device>`, which shows another device's plans
from its records, even while it's off, and `--device` on `sietch snapshots`
and `sietch restore`, which restore from another device's backups. A device
not heard from for two days, and a plan a day past due without a backup,
show as stale.
