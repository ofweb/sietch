//! Receives in the core: queueing them when the device they receive from
//! has a new run or their rule changed, and recording how they went.

use sietch_config::{Receive, ReceiveSpec};
use sietch_proto::{
    Change, Failure, JobResult, ReceiveSummary, ReceiveView, ReceivesView, Response,
};
use sietch_rules::MatcherSpec;
use sietch_sched::JobKind;
use sietch_types::{DestinationId, DeviceId, JobPriority, UnixTime};

use super::{Core, Replier, shared_failed};
use crate::host::Host;
use crate::ops;
use crate::runner::Runner;

/// How long a failed receive waits before it tries again.
const RETRY_AFTER: i64 = 15 * 60;

/// The rule as it is recorded with a receive's status: a different one
/// means the rule changed.
pub(super) fn rule_key(receive: &Receive) -> String {
    serde_json::to_string(&receive.spec).unwrap_or_default()
}

impl<H: Host, R: Runner> Core<H, R> {
    /// The receives in the config, and how their copies are.
    pub(super) fn receives(&self) -> Result<ReceivesView, Failure> {
        let Some(loaded) = self.config.loaded.as_ref() else {
            return Ok(ReceivesView {
                now: self.host.now(),
                receives: Vec::new(),
            });
        };
        let counts = self.shared.copy_counts().map_err(|e| shared_failed(&e))?;
        let mut receives = Vec::new();
        for receive in &loaded.receives {
            let status = self
                .shared
                .receive_status(receive.name())
                .map_err(|e| shared_failed(&e))?;
            let (copies, bytes) = counts.get(receive.name()).copied().unwrap_or_default();
            receives.push(ReceiveView {
                name: receive.name().to_owned(),
                from: receive.spec.from.clone(),
                folder: receive.folder.clone(),
                into: receive.into.clone(),
                matcher: receive.spec.matcher.to_string(),
                enabled: receive.spec.enabled,
                copies,
                bytes,
                last_at: status.as_ref().map(|status| status.finished_at),
                last: status.as_ref().and_then(|status| status.summary.clone()),
                error: status.and_then(|status| status.error),
            });
        }
        Ok(ReceivesView {
            now: self.host.now(),
            receives,
        })
    }

    /// Adds a receive from `from`, a device this one is paired with.
    pub(super) fn receive_add(
        &self,
        reply: &Replier,
        spec: ReceiveSpec,
    ) -> Result<Option<Response>, Failure> {
        if &spec.from == self.shared.device() {
            return Err(Failure::new(
                "a receive copies another device's files; this device's are already here",
            ));
        }
        let paired = self
            .trusted()?
            .get(&spec.from)
            .is_some_and(|trusted| trusted.until.is_none());
        if !paired {
            return Err(Failure::new(format!(
                "`{}` isn't a device this one is paired with; `sietch devices` lists them",
                spec.from
            )));
        }
        // Checked here too, so a mistake reads as the rule's, not the
        // config file's.
        Receive::new(spec.clone(), &self.paths.home)
            .map_err(|reason| Failure::new(format!("receive `{}`: {reason}", spec.name)))?;
        let now = self.host.now();
        self.off_core_changing(reply, &[Change::Config, Change::Status], move |paths| {
            ops::receive_add(paths, &spec, now)
        })
    }

    /// Takes a receive out of the config. Its copies are removed by a job
    /// [`Self::queue_receives`] queues once it's gone, unless `keep`: then
    /// they are forgotten here first, and stay as ordinary files.
    pub(super) fn receive_remove(
        &mut self,
        reply: &Replier,
        name: String,
        keep: bool,
    ) -> Result<Option<Response>, Failure> {
        let configured = self
            .config
            .loaded
            .as_ref()
            .is_some_and(|loaded| loaded.receive(&name).is_some());
        if !configured {
            return Err(Failure::new(format!(
                "there is no receive `{name}`; `sietch receive ls` lists them"
            )));
        }
        if keep {
            self.shared
                .forget_receive(&name)
                .map_err(|e| shared_failed(&e))?;
        }
        let now = self.host.now();
        self.off_core_changing(reply, &[Change::Config, Change::Status], move |paths| {
            ops::receive_remove(paths, &name, now)
        })
    }

    /// The spec `receive_add` asks for, as the config would have it.
    pub(super) fn receive_spec(
        name: String,
        from: DeviceId,
        matcher: MatcherSpec,
        into: String,
    ) -> ReceiveSpec {
        ReceiveSpec {
            name,
            from,
            matcher,
            into,
            enabled: true,
        }
    }

    /// Where a receive from `from` reads first: the destination of its
    /// newest run, if this computer has it, or else any destination here.
    pub(super) fn receive_destination(&self, from: &DeviceId) -> Option<DestinationId> {
        let loaded = self.config.loaded.as_ref()?;
        let newest = self
            .shared
            .runs(from, None)
            .ok()
            .and_then(|runs| runs.into_iter().next())
            .map(|run| run.destination)
            .filter(|dest| loaded.config.destination.contains_key(dest));
        newest.or_else(|| loaded.config.destination.keys().next().cloned())
    }

    fn receive_queued(&self, name: &str) -> bool {
        self.queue
            .waiting()
            .map(|(job, _)| job)
            .chain(self.queue.running().map(|(job, _)| job))
            .any(|job| matches!(&job.kind, JobKind::Receive { receive, .. } if receive == name))
    }

    /// Whether `receive` has something to catch up with.
    fn receive_due(&self, receive: &Receive, now: UnixTime) -> bool {
        let Ok(status) = self.shared.receive_status(receive.name()) else {
            return false;
        };
        let Some(status) = status else {
            return true;
        };
        if status.rule != rule_key(receive) {
            return true;
        }
        if status.error.is_some() {
            return now.as_secs() >= status.finished_at.as_secs() + RETRY_AFTER;
        }
        let newest = self.shared.newest_run(&receive.spec.from).ok().flatten();
        newest > status.seen_run
    }

    /// Whether a receive taken out of the config still has copies to
    /// remove: unless removing them failed a moment ago.
    fn removal_due(&self, name: &str, now: UnixTime) -> bool {
        match self.shared.receive_status(name) {
            Ok(Some(status)) if status.error.is_some() => {
                now.as_secs() >= status.finished_at.as_secs() + RETRY_AFTER
            }
            Ok(_) => true,
            Err(_) => false,
        }
    }

    /// Queues the receives that are due, and the removal of the copies of
    /// receives taken out of the config, however they were.
    pub(super) fn queue_receives(&mut self, now: UnixTime) {
        let Some(loaded) = self.config.loaded.clone() else {
            return;
        };
        let mut due = Vec::new();
        for receive in &loaded.receives {
            if receive.spec.enabled
                && !self.receive_queued(receive.name())
                && self.receive_due(receive, now)
            {
                due.push((receive.name().to_owned(), Some(receive.spec.from.clone())));
            }
        }
        let known = self.shared.receive_names().unwrap_or_default();
        for name in known {
            if loaded.receive(&name).is_none()
                && !self.receive_queued(&name)
                && self.removal_due(&name, now)
            {
                due.push((name, None));
            }
        }
        for (name, from) in due {
            let kind = JobKind::Receive {
                receive: name,
                destination: from.and_then(|from| self.receive_destination(&from)),
            };
            match self.enqueue(kind, JobPriority::Normal) {
                Ok(_) => self.changed(&[Change::Queue]),
                Err(failure) => eprintln!("{}", failure.one_line()),
            }
        }
    }

    /// Records how the receive `name` went.
    pub(super) fn receive_finished(
        &mut self,
        name: &str,
        result: &Result<JobResult, Failure>,
        cancelled: bool,
    ) {
        if cancelled {
            return;
        }
        let rule = self
            .config
            .loaded
            .as_ref()
            .and_then(|l| l.receive(name).cloned());
        let Some(rule) = rule else {
            // A receive taken out of the config has nothing left to show
            // once its copies are gone; one that couldn't get to them tries
            // again later.
            let stored = match result {
                Err(failure) => {
                    let from = self
                        .shared
                        .receive_status(name)
                        .ok()
                        .flatten()
                        .map_or_else(|| self.shared.device().clone(), |status| status.device);
                    let now = self.host.now();
                    self.shared.receive_ran(name, &from, "", now, Err(failure))
                }
                Ok(_) => self.shared.forget_receive(name),
            };
            if let Err(err) = stored {
                eprintln!("{}", shared_failed(&err).one_line());
            }
            return;
        };
        let summary: Result<&ReceiveSummary, &Failure> = match result {
            Ok(JobResult::Receive(summary)) => Ok(summary),
            Ok(_) => return,
            Err(failure) => Err(failure),
        };
        let now = self.host.now();
        if let Err(err) =
            self.shared
                .receive_ran(name, &rule.spec.from, &rule_key(&rule), now, summary)
        {
            eprintln!("{}", shared_failed(&err).one_line());
        }
    }
}
