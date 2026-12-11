# ADR-0006: Shared state as SQLite session records

Status: Accepted

## Context

Every paired device must browse every device's files, versions, status, alerts, and settings—even while other devices are offline—without a central server. The only shared medium is off-site storage holding immutable files under add-only keys, which cannot support live database locks or in-place file rewrites.

## Decision

1. **Two rebuildable SQLite databases per device:** `shared.db` holds every device's shared tables plus local sync bookkeeping; `local.db` holds device-local runtime state (jobs, queue, caches). `shared.db` rebuilds from storage records, and `local.db` rebuilds from scratch.
2. **One writer per row:** every shared table's primary key begins with its owning device ID, and each device writes only its own rows.
3. **Publish SQLite session patchsets as immutable records:** each device writes its own changes inside a SQLite session, compresses the patchset with zstd, encrypts and signs it, and publishes it as a new never-overwritten record file in every destination. Readers apply each device's records in sequence on a separate connection.
4. **Checkpoints for fresh devices and recovery:** devices periodically publish a full checkpoint record holding all of their rows as inserts so new or rebuilt devices catch up without replaying full history.
5. **Grow-only schema evolution:** schemas only add tables or trailing columns with defaults; columns are never dropped, renamed, or retyped, and primary keys never change. Readers refuse records carrying a newer schema version than they understand and ask the user to update sietch.

*(Exact wire format, checkpoint cadence, and sync bookkeeping are specified in [ADR-0010](0010-records-keys-and-sync.md); per-device repositories, read-only peer settings, and peer-list trust are specified in [ADR-0011](0011-devices-and-read-keys.md).)*

## Rationale

SQLite session patchsets are fast, compact (kilobytes per day compressed), compatible with append-only storage, and let every device run instant local queries without coordination or a server.

## Scope

Applies to `sietch-store`, `sietch-catalog`, and daemon record publication and synchronization.

## Consequences

- Catalog, status, alerts, and settings share one synchronization mechanism with eventual consistency across sync passes.
- Record wire format and SQLite schema versions form a strict compatibility surface tested across versions.

## Related records

- [ADR-0010: Records, device keys and sync](0010-records-keys-and-sync.md)
- [ADR-0011: Devices, pairing and read keys](0011-devices-and-read-keys.md)
- [ADR-0017: Held runs, alerts, checks and notifications](0017-held-runs-and-alerts.md)
