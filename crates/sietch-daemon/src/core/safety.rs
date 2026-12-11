//! Safety and telling people about problems (ADR 0017): held runs and
//! their release, scheduled checks of this device's repositories, the
//! inbox built from every device's alerts, desktop notifications and
//! healthchecks pings.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use sietch_config::Ping;
use sietch_proto::{Alert, AlertKind, Failure, InboxItem, InboxView, JobResult, Response};
use sietch_sched::{History, JobKind, next_run};
use sietch_store::PlanOutcome;
use sietch_types::{DestinationId, DeviceId, JobPriority, PlanId, UnixTime};

use super::{Core, shared_failed};
use crate::host::Host;
use crate::runner::Runner;

/// How long a ping may take before it's given up.
const PING_TIMEOUT: Duration = Duration::from_secs(10);

impl<H: Host, R: Runner> Core<H, R> {
    /// Releases one of this device's held runs.
    pub(super) fn run_release(&mut self, run: u64) -> Result<Response, Failure> {
        let device = self.shared.device().clone();
        let view = self
            .shared
            .run(&device, run)
            .map_err(|e| shared_failed(&e))?
            .ok_or_else(|| Failure::new(format!("this device has no run {run}")))?;
        if view.held.is_none() {
            return Err(Failure::new(format!("run {run} isn't held")));
        }
        let now = self.host.now();
        let (released, _) = self
            .shared
            .commit(now, |writer| writer.release_run(run, now))
            .map_err(|e| shared_failed(&e))?;
        if !released {
            return Err(Failure::new(format!("run {run} was released already")));
        }
        let run = self
            .shared
            .run(&device, run)
            .map_err(|e| shared_failed(&e))?
            .ok_or_else(|| Failure::new(format!("run {run} went missing")))?;
        Ok(Response::Released { run })
    }

    /// Queues a check of each destination this device's plans back up to
    /// whose schedule says it's due. The first comes one interval after the
    /// device first knew the destination, not at once.
    pub(super) fn queue_checks(&mut self, now: UnixTime) {
        let Some(loaded) = self.config.loaded.clone() else {
            return;
        };
        let used: BTreeSet<&DestinationId> = loaded
            .config
            .plan
            .values()
            .map(|p| &p.destination)
            .collect();
        let tz = self.host.time_zone();
        for destination in used {
            let Some(config) = loaded.config.destination.get(destination) else {
                continue;
            };
            let kind = JobKind::Check {
                destination: destination.clone(),
                read_data: false,
            };
            if self.queue.has(&kind) {
                continue;
            }
            let status = match self.shared.check_status(destination, now) {
                Ok(status) => status,
                Err(err) => {
                    eprintln!("{}", shared_failed(&err).one_line());
                    continue;
                }
            };
            let history = History {
                last_attempt: Some(status.checked_at.unwrap_or(status.known_at)),
                failures: 0,
            };
            if next_run(config.check_schedule(), history, &tz).is_due(now) {
                match self.enqueue(kind, JobPriority::Background) {
                    Ok(_) => self.changed(&[sietch_proto::Change::Queue]),
                    Err(failure) => eprintln!("{}", failure.one_line()),
                }
            }
        }
    }

    /// Records how a check went: a failure raises the destination's alert,
    /// a pass resolves it. A cancelled check says nothing.
    pub(super) fn check_finished(
        &mut self,
        destination: &DestinationId,
        result: &Result<JobResult, Failure>,
        cancelling: bool,
    ) {
        if cancelling {
            return;
        }
        let now = self.host.now();
        if let Err(err) = self.shared.checked(destination, result.as_ref().err(), now) {
            eprintln!("{}", shared_failed(&err).one_line());
        }
    }

    /// Pings the plan's healthchecks URL, if it has one, on a thread of its
    /// own: a slow or dead server never holds anything up.
    pub(super) fn ping(&self, plan: &PlanId, outcome: &PlanOutcome) {
        let Some(ping) = self
            .config
            .loaded
            .as_ref()
            .and_then(|l| l.config.plan.get(plan))
            .and_then(|p| p.ping.clone())
        else {
            return;
        };
        let failure = match outcome {
            PlanOutcome::Succeeded => None,
            PlanOutcome::Failed(failure) => Some(failure.one_line()),
            PlanOutcome::Cancelled => return,
        };
        let secrets = self.secrets.clone();
        let plan = plan.clone();
        std::thread::spawn(move || {
            let url = match ping {
                Ping::Url(url) => url,
                Ping::Secret(reference) => match secrets.resolve(&reference) {
                    Ok(secret) => secret.expose_secret().trim().to_owned(),
                    Err(err) => {
                        eprintln!("plan `{plan}`: can't read its ping URL: {err}");
                        return;
                    }
                },
            };
            let url = url.trim_end_matches('/');
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .timeout_global(Some(PING_TIMEOUT))
                .build()
                .into();
            let sent = match &failure {
                None => agent.post(url).send_empty(),
                Some(failure) => agent.post(&format!("{url}/fail")).send(failure.as_str()),
            };
            // The URL is a credential of sorts: say which plan, not where.
            if let Err(err) = sent {
                eprintln!("plan `{plan}`: its ping failed: {err}");
            }
        });
    }

    /// Tells this computer's person about alerts that are new, or came
    /// back, as desktop notifications, unless `[notify] desktop` is off.
    pub(super) fn notify_alerts(&mut self) {
        let desktop = self
            .config
            .loaded
            .as_ref()
            .is_some_and(|l| l.config.notify.unwrap_or_default().desktop);
        if !desktop || !self.knows_own_records() {
            return;
        }
        let removed: BTreeSet<DeviceId> = self
            .shared
            .peers()
            .map(|peers| {
                peers
                    .into_iter()
                    .filter(|peer| peer.removed.is_some())
                    .map(|peer| peer.device)
                    .collect()
            })
            .unwrap_or_default();
        let alerts = match self.shared.alerts_to_notify() {
            Ok(alerts) => alerts,
            Err(err) => {
                eprintln!("{}", shared_failed(&err).one_line());
                return;
            }
        };
        let notes: Vec<(String, String)> = alerts
            .iter()
            .filter(|alert| !removed.contains(&alert.device))
            .map(|alert| self.note(alert))
            .collect();
        if notes.is_empty() {
            return;
        }
        std::thread::spawn(move || {
            for (title, body) in notes {
                sietch_os::notify(&title, &body);
            }
        });
    }

    /// An alert as a notification's title and body.
    fn note(&self, alert: &Alert) -> (String, String) {
        let on = if &alert.device == self.shared.device() {
            String::new()
        } else {
            format!(" on {}", alert.device)
        };
        let error = || {
            alert
                .error
                .as_ref()
                .map_or_else(String::new, Failure::one_line)
        };
        match alert.kind {
            AlertKind::PlanFailed => (
                format!("Backups of `{}`{on} are failing", alert.subject),
                error(),
            ),
            AlertKind::CheckFailed => (
                format!("The check of `{}`{on} found problems", alert.subject),
                error(),
            ),
            AlertKind::RunHeld => {
                let held = alert
                    .subject
                    .parse()
                    .ok()
                    .and_then(|run| self.shared.run(&alert.device, run).ok().flatten());
                let body =
                    held.as_ref()
                        .and_then(|run| run.held)
                        .map_or_else(String::new, |held| {
                            format!(
                                "{}% of its files changed or went. Cleanup keeps everything \
                             before it until it's released.",
                                held.hold.percent()
                            )
                        });
                let what = held.map_or_else(
                    || format!("Run {}", alert.subject),
                    |run| format!("Run {} of `{}`", run.run, run.plan),
                );
                (format!("{what}{on} is held"), body)
            }
        }
    }

    /// What needs looking at: this device's config, every device's alerts,
    /// overdue plans and silence, and this device's receives. Held runs
    /// first: they may be harm in progress.
    pub(super) fn inbox(&self) -> Result<InboxView, Failure> {
        let devices = self.devices()?;
        let live: BTreeSet<&DeviceId> = devices
            .devices
            .iter()
            .filter(|d| d.removed_at.is_none())
            .map(|d| &d.device)
            .collect();
        let mut problems = Vec::new();
        let mut held = Vec::new();
        let mut failing = Vec::new();
        let mut stale = Vec::new();
        let mut last_success: BTreeMap<(DeviceId, PlanId), UnixTime> = BTreeMap::new();
        for device in devices.devices.iter().filter(|d| d.removed_at.is_none()) {
            if device.stale {
                stale.push(InboxItem::DeviceStale {
                    device: device.device.clone(),
                    seen_at: device.seen_at,
                });
            }
            let status = if device.this {
                self.status()
            } else {
                self.remote_status(device.device.clone())
            };
            let Ok(status) = status else { continue };
            if let Some(problem) = status.config_problem.clone() {
                problems.push(InboxItem::ConfigProblem {
                    device: device.device.clone(),
                    problem,
                });
            }
            for plan in status.plans {
                if let Some(at) = plan.last_success {
                    last_success.insert((device.device.clone(), plan.plan.clone()), at);
                }
                if plan.failures == 0 && plan.stale {
                    stale.push(InboxItem::PlanStale {
                        device: device.device.clone(),
                        plan: plan.plan.clone(),
                        last_success: plan.last_success,
                    });
                }
            }
        }
        let alerts = self.shared.open_alerts().map_err(|e| shared_failed(&e))?;
        for alert in alerts.into_iter().filter(|a| live.contains(&a.device)) {
            match alert.kind {
                AlertKind::PlanFailed => {
                    let Ok(plan) = alert.subject.parse::<PlanId>() else {
                        continue;
                    };
                    failing.push(InboxItem::PlanFailed {
                        last_success: last_success
                            .get(&(alert.device.clone(), plan.clone()))
                            .copied(),
                        device: alert.device,
                        plan,
                        since: alert.first_at,
                        failures: alert.count,
                        error: alert.error,
                    });
                }
                AlertKind::RunHeld => {
                    let run = alert
                        .subject
                        .parse()
                        .ok()
                        .and_then(|run| self.shared.run(&alert.device, run).ok().flatten());
                    let Some(run) = run else { continue };
                    let Some(hold) = run.held else { continue };
                    held.push(InboxItem::RunHeld {
                        device: alert.device,
                        plan: run.plan,
                        run: run.run,
                        started_at: run.started_at,
                        hold: hold.hold,
                    });
                }
                AlertKind::CheckFailed => {
                    let Ok(destination) = alert.subject.parse() else {
                        continue;
                    };
                    failing.push(InboxItem::CheckFailed {
                        device: alert.device,
                        destination,
                        at: alert.last_at,
                        error: alert.error,
                    });
                }
            }
        }
        for receive in self.receives()?.receives {
            if let Some(error) = receive.error {
                failing.push(InboxItem::ReceiveFailed {
                    receive: receive.name,
                    from: receive.from,
                    at: receive.last_at,
                    error,
                });
            } else if let Some(last) = receive
                .last
                .filter(|last| !last.in_the_way.is_empty() || !last.failed.is_empty())
            {
                failing.push(InboxItem::ReceiveInTheWay {
                    receive: receive.name,
                    from: receive.from,
                    in_the_way: last.in_the_way,
                    failed: last.failed,
                });
            }
        }
        problems.extend(held);
        problems.extend(failing);
        problems.extend(stale);
        Ok(InboxView {
            now: devices.now,
            device: self.shared.device().clone(),
            items: problems,
        })
    }
}
