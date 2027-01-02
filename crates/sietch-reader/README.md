# Direct reader prototype

This Rust library exercises the storage path for a future phone client.
It can retrieve a version from a reachable repository with the owner offline.
It does not provide a mobile app, device enrollment or cloud authorization.

## Trust boundaries

1. Obtain the owner, reader and destination identifiers and the owner's
   signing key through trusted enrollment. Pin those values independently
   of storage. The reader needs its own device key and a sealed repository
   password issued by the owner.
2. Supply storage credentials whose **provider** denies writes and deletes.
   The library also blocks mutations. A repository key alone cannot impose
   a read-only grant. Catalog records can contain metadata for other
   destinations on the same owner. Filtering the display by destination
   does not provide metadata isolation.
3. Pass the last accepted sequence to `Reader::refresh`. Store the returned
   sequence securely for the next refresh. On first enrollment, a trusted
   minimum is needed to detect a stale but valid catalog. The caller unlocks
   the sealed password through a keystore callback.
4. Use `list` and `versions`, then pass the chosen path and `since_run` to
   `open`. Write into a temporary file and expose it only after success.
   Discard partial output on error. If retention removed a snapshot, let
   the user choose another version explicitly.
5. Revoke the storage credential to block new downloads. Remove local
   credentials and cached data separately. Revocation cannot recall copies
   already opened or exported.

Run `cargo test -p sietch-reader --test direct` to exercise a disposable
HTTP Drive fixture with two versions of a PDF, missing snapshots, invalid
trust, rollback, mutation refusal and revocation. Real provider permissions,
mobile keystores and background behavior remain unverified.
