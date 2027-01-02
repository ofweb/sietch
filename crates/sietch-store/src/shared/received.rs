//! What receives need from `shared.db`: the other device's latest files,
//! and the copies this device holds and how each receive went. The copies
//! and statuses are this device's alone and never published.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use rusqlite::{OptionalExtension, params};
use sietch_catalog::{Current, Held, Listed};
use sietch_proto::{Failure, ReceiveSummary};
use sietch_types::{ByteSize, DeviceId, PlanId, UnixTime};

use super::{SharedError, file_kind, from_sql_u64, id, sql_u64, time};
use crate::Shared;

/// How a receive last went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiveStatus {
    pub device: DeviceId,
    /// The rule as it was, so a changed one runs again.
    pub rule: String,
    pub finished_at: UnixTime,
    pub seen_run: Option<u64>,
    pub summary: Option<ReceiveSummary>,
    pub error: Option<Failure>,
}

fn json<T: serde::de::DeserializeOwned>(text: Option<String>) -> Option<T> {
    text.and_then(|t| serde_json::from_str(&t).ok())
}

impl Shared {
    /// The latest version of each of `device`'s paths at or below `folder`,
    /// in every plan that has it.
    pub fn files_below(
        &self,
        device: &DeviceId,
        folder: &str,
    ) -> Result<Vec<(PlanId, Current)>, SharedError> {
        let below = format!("{}/", folder.trim_end_matches('/'));
        let mut stmt = self.conn.prepare(
            "SELECT plan, path, since_run, kind, size, mtime FROM file_version
             WHERE device = ?1 AND until_run IS NULL
               AND (path = ?2 OR substr(path, 1, length(?3)) = ?3)
             ORDER BY path, plan",
        )?;
        let rows = stmt
            .query_map(params![device.as_str(), folder, below], |row| {
                Ok((
                    id(&row.get::<_, String>(0)?)?,
                    Current {
                        since_run: from_sql_u64(row.get(2)?),
                        version: Listed {
                            path: row.get(1)?,
                            kind: file_kind(&row.get::<_, String>(3)?)?,
                            size: from_sql_u64(row.get(4)?),
                            mtime: time(row.get(5)?),
                            content: None,
                        },
                    },
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// The number of `device`'s newest run.
    pub fn newest_run(&self, device: &DeviceId) -> Result<Option<u64>, SharedError> {
        let run: Option<i64> = self.conn.query_row(
            "SELECT max(run) FROM run WHERE device = ?1",
            [device.as_str()],
            |row| row.get(0),
        )?;
        Ok(run.map(from_sql_u64))
    }

    /// The original saved path for a received file on this computer.
    pub fn copy_source(&self, target: &str) -> Result<Option<(DeviceId, String)>, SharedError> {
        Ok(self
            .conn
            .prepare_cached("SELECT device, source FROM received WHERE target = ?1")?
            .query_row([target], |row| {
                Ok((id(&row.get::<_, String>(0)?)?, row.get(1)?))
            })
            .optional()?)
    }

    /// The copies `receive` holds.
    pub fn copies(&self, receive: &str) -> Result<Vec<Held>, SharedError> {
        let mut stmt = self.conn.prepare(
            "SELECT target, source, size, mtime FROM received WHERE receive = ?1 ORDER BY target",
        )?;
        let rows = stmt
            .query_map([receive], |row| {
                Ok(Held {
                    target: row.get(0)?,
                    source: row.get(1)?,
                    size: from_sql_u64(row.get(2)?),
                    mtime: time(row.get(3)?),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Where every copy is: what this device's own backups leave out.
    pub fn copy_targets(&self) -> Result<HashSet<String>, SharedError> {
        let mut stmt = self.conn.prepare("SELECT target FROM received")?;
        let rows = stmt
            .query_map([], |row| row.get(0))?
            .collect::<Result<HashSet<String>, _>>()?;
        Ok(rows)
    }

    /// Every receive this device has copies or a status of, configured
    /// or not.
    pub fn receive_names(&self) -> Result<BTreeSet<String>, SharedError> {
        let mut stmt = self.conn.prepare(
            "SELECT receive FROM receive_status UNION SELECT DISTINCT receive FROM received",
        )?;
        let rows = stmt
            .query_map([], |row| row.get(0))?
            .collect::<Result<BTreeSet<String>, _>>()?;
        Ok(rows)
    }

    /// How many copies each receive holds, and their size.
    pub fn copy_counts(&self) -> Result<BTreeMap<String, (u64, ByteSize)>, SharedError> {
        let mut stmt = self
            .conn
            .prepare("SELECT receive, count(*), sum(size) FROM received GROUP BY receive")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    (
                        from_sql_u64(row.get(1)?),
                        ByteSize::from_bytes(from_sql_u64(
                            row.get::<_, Option<i64>>(2)?.unwrap_or(0),
                        )),
                    ),
                ))
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Records `copy` as one of `receive`'s, in place of any copy there.
    pub fn keep_copy(
        &self,
        receive: &str,
        device: &DeviceId,
        copy: &Held,
    ) -> Result<(), SharedError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO received (target, receive, device, source, size, mtime)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                copy.target,
                receive,
                device.as_str(),
                copy.source,
                sql_u64(copy.size),
                copy.mtime.map(UnixTime::as_secs),
            ],
        )?;
        Ok(())
    }

    /// Stops keeping the copy at `target`; the file, if any, stays.
    pub fn forget_copy(&self, target: &str) -> Result<(), SharedError> {
        self.conn
            .execute("DELETE FROM received WHERE target = ?1", [target])?;
        Ok(())
    }

    /// Stops keeping every copy of `receive`, and its status: the files
    /// stay, as this device's own.
    pub fn forget_receive(&self, receive: &str) -> Result<(), SharedError> {
        self.conn
            .execute("DELETE FROM received WHERE receive = ?1", [receive])?;
        self.conn
            .execute("DELETE FROM receive_status WHERE receive = ?1", [receive])?;
        Ok(())
    }

    /// Records how `receive` went.
    pub fn receive_ran(
        &self,
        receive: &str,
        device: &DeviceId,
        rule: &str,
        at: UnixTime,
        result: Result<&ReceiveSummary, &Failure>,
    ) -> Result<(), SharedError> {
        let (seen_run, summary, error) = match result {
            Ok(summary) => (
                summary.seen_run.map(sql_u64),
                serde_json::to_string(summary).ok(),
                None,
            ),
            // A failed receive keeps the run it last caught up with, so
            // it tries again rather than thinking it is done.
            Err(failure) => (
                self.receive_status(receive)?
                    .and_then(|s| s.seen_run)
                    .map(sql_u64),
                None,
                serde_json::to_string(failure).ok(),
            ),
        };
        self.conn.execute(
            "INSERT OR REPLACE INTO receive_status
                 (receive, device, rule, finished_at, seen_run, summary, error)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                receive,
                device.as_str(),
                rule,
                at.as_secs(),
                seen_run,
                summary,
                error
            ],
        )?;
        Ok(())
    }

    /// How `receive` last went.
    pub fn receive_status(&self, receive: &str) -> Result<Option<ReceiveStatus>, SharedError> {
        Ok(self
            .conn
            .query_row(
                "SELECT device, rule, finished_at, seen_run, summary, error
                 FROM receive_status WHERE receive = ?1",
                [receive],
                |row| {
                    Ok(ReceiveStatus {
                        device: id(&row.get::<_, String>(0)?)?,
                        rule: row.get(1)?,
                        finished_at: UnixTime::from_secs(row.get(2)?),
                        seen_run: row.get::<_, Option<i64>>(3)?.map(from_sql_u64),
                        summary: json(row.get(4)?),
                        error: json(row.get(5)?),
                    })
                },
            )
            .optional()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(name: &str, size: u64) -> Held {
        Held {
            target: format!("/home/u/Photos/{name}"),
            source: format!("/home/d/Photos/{name}"),
            size,
            mtime: Some(UnixTime::from_secs(10)),
        }
    }

    #[test]
    fn copies_are_kept_counted_and_forgotten() {
        let shared = Shared::open_in_memory(DeviceId::new("laptop").unwrap(), "test").unwrap();
        let desk = DeviceId::new("desk").unwrap();
        shared
            .keep_copy("photos", &desk, &held("a.jpg", 3))
            .unwrap();
        shared
            .keep_copy("photos", &desk, &held("b.jpg", 4))
            .unwrap();
        shared
            .keep_copy("photos", &desk, &held("b.jpg", 5))
            .unwrap();
        assert_eq!(
            shared.copies("photos").unwrap(),
            [held("a.jpg", 3), held("b.jpg", 5)]
        );
        assert_eq!(
            shared.copy_counts().unwrap()["photos"],
            (2, ByteSize::from_bytes(8))
        );
        assert!(
            shared
                .copy_targets()
                .unwrap()
                .contains("/home/u/Photos/a.jpg")
        );
        let target = "/home/u/Photos/a.jpg";
        assert_eq!(
            shared.copy_source(target).unwrap(),
            Some((desk.clone(), held("a.jpg", 3).source))
        );
        shared.forget_copy(target).unwrap();
        assert_eq!(shared.copy_source(target).unwrap(), None);
        assert_eq!(
            shared
                .receive_names()
                .unwrap()
                .into_iter()
                .collect::<Vec<_>>(),
            ["photos"]
        );
        assert_eq!(shared.copies("photos").unwrap(), [held("b.jpg", 5)]);

        let summary = ReceiveSummary {
            receive: "photos".into(),
            from: desk.clone(),
            fetched: 1,
            fetched_bytes: ByteSize::from_bytes(5),
            adopted: 0,
            removed: 0,
            in_the_way: vec![],
            failed: vec![],
            seen_run: Some(7),
        };
        let at = UnixTime::from_secs(100);
        shared
            .receive_ran("photos", &desk, "rule", at, Ok(&summary))
            .unwrap();
        let failure = Failure::new("the nas is unplugged");
        shared
            .receive_ran("photos", &desk, "rule", at, Err(&failure))
            .unwrap();
        let status = shared.receive_status("photos").unwrap().unwrap();
        assert_eq!(status.seen_run, Some(7));
        assert_eq!(status.error, Some(failure));
        assert_eq!(status.summary, None);

        shared.forget_receive("photos").unwrap();
        assert!(shared.copies("photos").unwrap().is_empty());
        assert_eq!(shared.receive_status("photos").unwrap(), None);
        assert!(shared.receive_names().unwrap().is_empty());
    }
}
