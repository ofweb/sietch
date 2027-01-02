//! Held runs and alerts: what each device publishes about its problems
//! ([ADR 0017](../../../.workflow/decisions/adr/0017-held-runs-and-alerts.md)), and what
//! this device keeps to itself about them: which it told its person about,
//! and when it last checked each destination.

use std::collections::HashSet;

use rusqlite::{OptionalExtension, params};
use sietch_catalog::Hold;
use sietch_proto::{Alert, AlertKind, Failure};
use sietch_types::{DestinationId, DeviceId, PlanId, UnixTime};

use super::{SharedError, Writer, id, sql_u64, time};
use crate::Shared;

/// When this device last checked its repository in a destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckStatus {
    /// When this device first knew the destination: the first check is due
    /// one interval after it.
    pub known_at: UnixTime,
    pub checked_at: Option<UnixTime>,
    pub error: Option<Failure>,
}

fn error_json(error: Option<&Failure>) -> Result<Option<String>, SharedError> {
    error
        .map(serde_json::to_string)
        .transpose()
        .map_err(|err| SharedError::Corrupt {
            what: "alert error",
            problem: err.to_string(),
        })
}

fn alert(row: &rusqlite::Row<'_>) -> rusqlite::Result<Alert> {
    let kind: String = row.get(1)?;
    Ok(Alert {
        device: id(&row.get::<_, String>(0)?)?,
        kind: AlertKind::parse(&kind).ok_or_else(|| {
            rusqlite::Error::FromSqlConversionFailure(
                1,
                rusqlite::types::Type::Text,
                format!("unknown alert kind `{kind}`").into(),
            )
        })?,
        subject: row.get(2)?,
        first_at: UnixTime::from_secs(row.get(3)?),
        last_at: UnixTime::from_secs(row.get(4)?),
        count: u32::try_from(row.get::<_, i64>(5)?).unwrap_or(u32::MAX),
        resolved_at: time(row.get(6)?),
        error: row
            .get::<_, Option<String>>(7)?
            .and_then(|text| serde_json::from_str(&text).ok()),
    })
}

const ALERT_COLUMNS: &str =
    "SELECT device, kind, subject, first_at, last_at, count, resolved_at, error FROM alert";

impl Writer<'_> {
    /// Raises an alert, or counts it again while it lasts. One that was
    /// resolved starts again from `now`.
    pub fn raise(
        &self,
        kind: AlertKind,
        subject: &str,
        error: Option<&Failure>,
        now: UnixTime,
    ) -> Result<(), SharedError> {
        self.tx.execute(
            "INSERT INTO alert (device, kind, subject, first_at, last_at, count, error)
             VALUES (?1, ?2, ?3, ?4, ?4, 1, ?5)
             ON CONFLICT (device, kind, subject) DO UPDATE SET
                 first_at = CASE WHEN resolved_at IS NULL THEN first_at ELSE ?4 END,
                 count = CASE WHEN resolved_at IS NULL THEN count + 1 ELSE 1 END,
                 last_at = ?4, resolved_at = NULL, error = ?5",
            params![
                self.device.as_str(),
                kind.as_str(),
                subject,
                now.as_secs(),
                error_json(error)?
            ],
        )?;
        Ok(())
    }

    /// Resolves an alert, if it's raised.
    pub fn resolve(
        &self,
        kind: AlertKind,
        subject: &str,
        now: UnixTime,
    ) -> Result<(), SharedError> {
        self.tx.execute(
            "UPDATE alert SET resolved_at = ?4
             WHERE device = ?1 AND kind = ?2 AND subject = ?3 AND resolved_at IS NULL",
            params![self.device.as_str(), kind.as_str(), subject, now.as_secs()],
        )?;
        Ok(())
    }

    /// Holds a run, and raises its alert.
    pub fn hold_run(
        &self,
        run: u64,
        plan: &PlanId,
        hold: &Hold,
        now: UnixTime,
    ) -> Result<(), SharedError> {
        self.tx.execute(
            "INSERT INTO held_run (device, run, plan, files_changed, files_removed, files_before)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                self.device.as_str(),
                sql_u64(run),
                plan.as_str(),
                sql_u64(hold.changed),
                sql_u64(hold.removed),
                sql_u64(hold.before)
            ],
        )?;
        self.raise(AlertKind::RunHeld, &run.to_string(), None, now)
    }

    /// Releases a held run and resolves its alert. False if the run isn't
    /// held, or was released already.
    pub fn release_run(&self, run: u64, now: UnixTime) -> Result<bool, SharedError> {
        let released = self.tx.execute(
            "UPDATE held_run SET released_at = ?3
             WHERE device = ?1 AND run = ?2 AND released_at IS NULL",
            params![self.device.as_str(), sql_u64(run), now.as_secs()],
        )?;
        self.resolve(AlertKind::RunHeld, &run.to_string(), now)?;
        Ok(released > 0)
    }
}

impl Shared {
    /// Every device's alerts that aren't resolved, oldest first.
    pub fn open_alerts(&self) -> Result<Vec<Alert>, SharedError> {
        let mut stmt = self.conn.prepare(&format!(
            "{ALERT_COLUMNS} WHERE resolved_at IS NULL ORDER BY first_at, device, kind, subject"
        ))?;
        let rows = stmt.query_map([], alert)?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Only snapshots known to be at or after the first open hold are
    /// eligible for cleanup. Run numbers stay ordered when clocks don't.
    pub fn snapshots_since_hold(
        &self,
        device: &DeviceId,
        plan: &PlanId,
    ) -> Result<Option<HashSet<String>>, SharedError> {
        let first: Option<i64> = self.conn.query_row(
            "SELECT MIN(run) FROM held_run
             WHERE device = ?1 AND plan = ?2 AND released_at IS NULL",
            params![device.as_str(), plan.as_str()],
            |row| row.get(0),
        )?;
        let Some(first) = first else {
            return Ok(None);
        };
        let mut stmt = self
            .conn
            .prepare("SELECT snapshot FROM run WHERE device = ?1 AND plan = ?2 AND run >= ?3")?;
        let snapshots = stmt
            .query_map(params![device.as_str(), plan.as_str(), first], |row| {
                row.get(0)
            })?
            .collect::<Result<HashSet<_>, _>>()?;
        Ok(Some(snapshots))
    }

    /// The alerts this computer told its person about, with when each began.
    fn notified(&self, alert: &Alert) -> Result<bool, SharedError> {
        let first_at: Option<i64> = self
            .conn
            .query_row(
                "SELECT first_at FROM alert_notified
                 WHERE device = ?1 AND kind = ?2 AND subject = ?3",
                params![alert.device.as_str(), alert.kind.as_str(), alert.subject],
                |row| row.get(0),
            )
            .optional()?;
        Ok(first_at == Some(alert.first_at.as_secs()))
    }

    /// The open alerts this computer hasn't told its person about yet, new
    /// ones and ones that came back, marked as told.
    pub fn alerts_to_notify(&mut self) -> Result<Vec<Alert>, SharedError> {
        let mut fresh = Vec::new();
        for alert in self.open_alerts()? {
            if !self.notified(&alert)? {
                fresh.push(alert);
            }
        }
        let tx = self.conn.transaction()?;
        for alert in &fresh {
            tx.execute(
                "INSERT INTO alert_notified (device, kind, subject, first_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (device, kind, subject) DO UPDATE SET first_at = ?4",
                params![
                    alert.device.as_str(),
                    alert.kind.as_str(),
                    alert.subject,
                    alert.first_at.as_secs()
                ],
            )?;
        }
        tx.commit()?;
        Ok(fresh)
    }

    /// When this device last checked `destination`, first noting that it
    /// knows it as of `now`.
    pub fn check_status(
        &self,
        destination: &DestinationId,
        now: UnixTime,
    ) -> Result<CheckStatus, SharedError> {
        self.conn.execute(
            "INSERT INTO check_status (destination, known_at) VALUES (?1, ?2)
             ON CONFLICT (destination) DO NOTHING",
            params![destination.as_str(), now.as_secs()],
        )?;
        Ok(self.conn.query_row(
            "SELECT known_at, checked_at, error FROM check_status WHERE destination = ?1",
            params![destination.as_str()],
            |row| {
                Ok(CheckStatus {
                    known_at: UnixTime::from_secs(row.get(0)?),
                    checked_at: time(row.get(1)?),
                    error: row
                        .get::<_, Option<String>>(2)?
                        .and_then(|text| serde_json::from_str(&text).ok()),
                })
            },
        )?)
    }

    /// Records how a check of `destination` went, and raises or resolves its
    /// alert.
    pub fn checked(
        &mut self,
        destination: &DestinationId,
        error: Option<&Failure>,
        now: UnixTime,
    ) -> Result<(), SharedError> {
        self.conn.execute(
            "INSERT INTO check_status (destination, known_at, checked_at, error)
             VALUES (?1, ?2, ?2, ?3)
             ON CONFLICT (destination) DO UPDATE SET checked_at = ?2, error = ?3",
            params![destination.as_str(), now.as_secs(), error_json(error)?],
        )?;
        self.commit(now, |writer| match error {
            Some(error) => writer.raise(
                AlertKind::CheckFailed,
                destination.as_str(),
                Some(error),
                now,
            ),
            None => writer.resolve(AlertKind::CheckFailed, destination.as_str(), now),
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared() -> Shared {
        let mut shared = Shared::open_in_memory("desk".parse().unwrap(), "0").unwrap();
        shared.start_new_device().unwrap();
        shared
    }

    fn at(secs: i64) -> UnixTime {
        UnixTime::from_secs(secs)
    }

    #[test]
    fn an_alert_is_counted_while_it_lasts_and_starts_again_when_it_comes_back() {
        let mut shared = shared();
        let failed = Failure::new("disk full");
        for now in [10, 20] {
            shared
                .commit(at(now), |w| {
                    w.raise(AlertKind::PlanFailed, "docs", Some(&failed), at(now))
                })
                .unwrap();
        }
        let open = shared.open_alerts().unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(
            (open[0].first_at, open[0].last_at, open[0].count),
            (at(10), at(20), 2)
        );
        assert_eq!(open[0].error, Some(failed.clone()));
        assert_eq!(shared.alerts_to_notify().unwrap().len(), 1);
        assert!(shared.alerts_to_notify().unwrap().is_empty());

        shared
            .commit(at(30), |w| w.resolve(AlertKind::PlanFailed, "docs", at(30)))
            .unwrap();
        assert!(shared.open_alerts().unwrap().is_empty());

        shared
            .commit(at(40), |w| {
                w.raise(AlertKind::PlanFailed, "docs", Some(&failed), at(40))
            })
            .unwrap();
        let open = shared.open_alerts().unwrap();
        assert_eq!((open[0].first_at, open[0].count), (at(40), 1));
        // It came back, so it's told again.
        assert_eq!(shared.alerts_to_notify().unwrap().len(), 1);
    }

    #[test]
    fn a_held_run_keeps_its_plan_until_released() {
        let mut shared = shared();
        let plan: PlanId = "docs".parse().unwrap();
        let hold = Hold {
            changed: 30,
            removed: 0,
            before: 40,
        };
        let run = crate::NewRun {
            plan: plan.clone(),
            destination: "usb".parse().unwrap(),
            snapshot: "abc".into(),
            started_at: at(100),
            finished_at: at(110),
            partial: false,
        };
        let (number, _) = shared
            .commit(at(110), |w| {
                let mut earlier = run.clone();
                earlier.snapshot = "previous".into();
                w.add_run(&earlier, &sietch_catalog::FileChanges::default())?;
                let number = w.add_run(&run, &sietch_catalog::FileChanges::default())?;
                w.hold_run(number, &plan, &hold, at(110))?;
                Ok(number)
            })
            .unwrap();
        let device = shared.device().clone();
        assert_eq!(
            shared.snapshots_since_hold(&device, &plan).unwrap(),
            Some(HashSet::from(["abc".to_owned()]))
        );
        let view = shared.run(&device, number).unwrap().unwrap();
        assert_eq!(view.held.unwrap().hold, hold);
        assert_eq!(shared.open_alerts().unwrap()[0].kind, AlertKind::RunHeld);

        let (released, _) = shared
            .commit(at(200), |w| w.release_run(number, at(200)))
            .unwrap();
        assert!(released);
        assert_eq!(shared.snapshots_since_hold(&device, &plan).unwrap(), None);
        assert!(shared.open_alerts().unwrap().is_empty());
        let view = shared.run(&device, number).unwrap().unwrap();
        assert_eq!(view.held.unwrap().released_at, Some(at(200)));
        let (again, _) = shared
            .commit(at(300), |w| w.release_run(number, at(300)))
            .unwrap();
        assert!(!again);
    }

    #[test]
    fn the_first_check_counts_from_when_the_destination_was_known() {
        let mut shared = shared();
        let usb: DestinationId = "usb".parse().unwrap();
        let status = shared.check_status(&usb, at(5)).unwrap();
        assert_eq!((status.known_at, status.checked_at), (at(5), None));
        assert_eq!(shared.check_status(&usb, at(9)).unwrap().known_at, at(5));
        shared
            .checked(&usb, Some(&Failure::new("pack missing")), at(20))
            .unwrap();
        assert_eq!(
            shared.open_alerts().unwrap()[0].kind,
            AlertKind::CheckFailed
        );
        shared.checked(&usb, None, at(30)).unwrap();
        assert!(shared.open_alerts().unwrap().is_empty());
        let status = shared.check_status(&usb, at(40)).unwrap();
        assert_eq!((status.checked_at, status.error), (Some(at(30)), None));
    }
}
