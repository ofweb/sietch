Added the catalog: after each run, sietch records every file the run backed
up and how it changed since the last run, and publishes it as signed,
encrypted records next to the backups in every destination. `sietch status`
reads plan history from it, so it survives losing the device's local data.
