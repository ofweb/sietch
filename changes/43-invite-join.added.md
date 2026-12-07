Added `sietch invite <device>` and `sietch join <file>` to pair computers.
The invite file carries the destinations (with secret references, never
passwords), the inviting device's keys and a one-time secret; the two are
paired once the inviting device has checked the new one's join proof. Each
then gives the other a read key to its repositories, sealed so only that
device can open it.
