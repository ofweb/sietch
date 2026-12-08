//! Receives in the core: queueing them when the device they receive from
//! has a new run or their rule changed, and recording how they went.

use sietch_config::Receive;
use sietch_proto::{Failure, JobResult, ReceiveSummary};
use sietch_sched::JobKind;
use sietch_types::{DestinationId, DeviceId, JobPriority, UnixTime};

use super::{Core, shared_failed};
use crate::host::Host;
use crate::runner::Runner;

/// How long a failed receive waits before it tries again.
const RETRY_AFTER: i64 = 15 * 60;

/// The rule as it is recorded with a receive's status: a different one
/// means the rule changed.
pub(super) fn rule_key(receive: &Receive) -> String {
    serde_json::to_string(&receive.spec).unwrap_or_default()
}

impl<H: Host, R: Runner> Core<H, R> {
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

    /// Queues the receives that are due.
    pub(super) fn queue_receives(&mut self, now: UnixTime) {
        let Some(loaded) = self.config.loaded.clone() else {
            return;
        };
        for receive in &loaded.receives {
            if !receive.spec.enabled
                || self.receive_queued(receive.name())
                || !self.receive_due(receive, now)
            {
                continue;
            }
            let kind = JobKind::Receive {
                receive: receive.name().to_owned(),
                destination: self.receive_destination(&receive.spec.from),
            };
            match self.enqueue(kind, JobPriority::Normal) {
                Ok(_) => self.changed(&[sietch_proto::Change::Queue]),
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
            // once its copies are gone.
            if let Err(err) = self.shared.forget_receive(name) {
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
