Each device now has its own repository in each destination (`<dest>/<device>/`),
which only it writes and cleans up, with a password derived from its device
key when the config names none. `sietch dest password <dest>` shows it, for
plain restic or for keeping a copy. Repositories at the root of a destination,
from earlier builds, aren't read any more.
