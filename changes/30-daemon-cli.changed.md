`sietch run`, `cleanup` and `restore` now queue a job in the daemon and
return; `--wait` follows it to the end with the same output and exit codes as
before. `dest ls|init` and `snapshots` are answered by the daemon.
