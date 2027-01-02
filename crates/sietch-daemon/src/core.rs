//! The core: the one owner of the queue, the schedules and `local.db`.
//! Everything reaches it as a [`CoreMsg`]; long work runs elsewhere and
//! comes back as one.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use sietch_catalog::FileKind;
use sietch_config::Loaded;
use sietch_proto::{
    Change, Comparison, Difference, DumpFormat, Event, Failure, FileDifference, FileVersion,
    JobResult, JobState, JobView, PlanView, ProgressView, QueueView, Reply, Request, Response,
    StatusView,
};
use sietch_sched::{
    Cancelled, Conditions, Job, JobKind, Pushed, Queue, Unmet, cleanup_due, next_run, plan_is_stale,
};
use sietch_secrets::Resolver;
use sietch_store::{JobRecord, Outcome, PlanOutcome, PlanStatus, Shared, SharedError, Store};
use sietch_types::{DestinationId, DeviceId, JobId, JobPriority, PlanId, UnixTime};
use tokio::sync::{broadcast, mpsc};

use crate::host::Host;
use crate::ops;
use crate::records::{self, RecordsCache, RecordsPass, RecordsReport};
use crate::runner::{Runner, WorkOrder};
use crate::web::UiAuth;
use crate::{Paths, config};

mod protect;
mod receiving;
mod safety;
mod setup;

/// How many finished jobs the queue view shows.
const FINISHED_SHOWN: usize = 20;

/// Where replies to one request go.
pub type Replier = mpsc::UnboundedSender<Reply>;
pub type CoreSender = mpsc::UnboundedSender<CoreMsg>;

pub enum CoreMsg {
    Request {
        request: Request,
        reply: Replier,
    },
    Progress {
        job: JobId,
        progress: ProgressView,
    },
    Finished {
        job: JobId,
        result: Result<JobResult, Failure>,
    },
    /// A pass over the destinations' records has ended.
    Records(Box<RecordsReport>),
    /// The web UI downloads a file or folder: `start` hears what it is (or
    /// why it can't be), then `out` gets the bytes.
    Download {
        of: ops::DumpOf,
        start: tokio::sync::oneshot::Sender<Result<(DumpFormat, String), Failure>>,
        out: mpsc::Sender<Result<bytes::Bytes, Failure>>,
    },
}

/// How often the destinations are read for other devices' records, and
/// this device's are written again where they failed to.
const RECORDS_EVERY: i64 = 10 * 60;

/// The passes over the destinations' records: one at a time.
#[derive(Default)]
struct RecordsState {
    running: bool,
    /// Asked for while one runs: another follows.
    again: bool,
    /// Who waits for the running pass, and for the next.
    waiting: Vec<Replier>,
    next_waiting: Vec<Replier>,
    cache: Option<RecordsCache>,
    due: Option<UnixTime>,
    /// The last pass's problems, as logged.
    problems: Vec<String>,
}

fn done(reply: &Replier, response: Response) {
    let _ = reply.send(Reply::Done(Box::new(response)));
}

fn fail(reply: &Replier, failure: Failure) {
    let _ = reply.send(Reply::Error(failure));
}

fn store_failed(err: &sietch_store::StoreError) -> Failure {
    crate::failure("the local database failed", err)
}

fn shared_failed(err: &SharedError) -> Failure {
    crate::failure("the shared database failed", err)
}

fn open_shared(paths: &Paths, device: DeviceId) -> Result<Shared, Failure> {
    crate::open_shared(&paths.data_dir, device)
}

/// A path as the catalog has it: absolute, `/`-separated, without a
/// trailing `/`.
fn catalog_path(path: &str) -> Result<String, Failure> {
    if !path.starts_with('/') {
        return Err(Failure::new(format!(
            "`{path}` isn't absolute; the catalog's paths start with `/`"
        )));
    }
    let trimmed = path.trim_end_matches('/');
    Ok(if trimmed.is_empty() {
        "/".to_owned()
    } else {
        trimmed.to_owned()
    })
}

fn no_run(device: &DeviceId, run: u64) -> Failure {
    Failure::new(format!(
        "`{device}` has no run {run} in the catalog; `sietch runs` lists them"
    ))
}

/// The config as last read: the files' text, and the last version that
/// loaded.
struct ConfigState {
    files: Vec<(PathBuf, String)>,
    loaded: Option<Arc<Loaded>>,
    problem: Option<Failure>,
}

pub struct Core<H: Host, R: Runner> {
    host: H,
    runner: R,
    store: Store,
    /// Every device's catalog and status, this device's included.
    shared: Shared,
    queue: Queue,
    paths: Paths,
    secrets: Arc<Resolver>,
    to_core: CoreSender,
    config: ConfigState,
    progress: HashMap<JobId, ProgressView>,
    followers: HashMap<JobId, Vec<Replier>>,
    records: RecordsState,
    /// What the web UI's event socket sends.
    changes: broadcast::Sender<Change>,
    ui: Option<Arc<UiAuth>>,
    started_at: Instant,
    onboarding: Arc<crate::onboarding::OnboardingState>,
}

impl<H: Host, R: Runner> Core<H, R> {
    /// A core over `store`, resuming the queue it holds. `to_core` is where
    /// jobs report back.
    pub fn new(
        host: H,
        runner: R,
        mut store: Store,
        paths: Paths,
        secrets: Arc<Resolver>,
        to_core: CoreSender,
        limit: usize,
    ) -> Result<Self, Failure> {
        let queue = store.load_queue(limit).map_err(|e| store_failed(&e))?;
        // The config names the device; until it loads, the hostname does.
        let device = config::read_sources(&paths.config_dir, &paths.home)
            .and_then(|files| config::load(&paths.config_dir, &paths.home, &files, None))
            .map_or_else(
                |_| DeviceId::from_hostname(&sietch_os::hostname()),
                |loaded| crate::device_id(&loaded.config),
            );
        let shared = open_shared(&paths, device)?;
        let mut core = Self {
            host,
            runner,
            store,
            shared,
            queue,
            paths,
            secrets,
            to_core,
            config: ConfigState {
                files: Vec::new(),
                loaded: None,
                problem: None,
            },
            progress: HashMap::new(),
            followers: HashMap::new(),
            records: RecordsState::default(),
            changes: broadcast::channel(256).0,
            ui: None,
            started_at: Instant::now(),
            onboarding: Arc::new(crate::onboarding::OnboardingState::new()),
        };
        core.refresh_config();
        core.start_records(Vec::new());
        Ok(core)
    }

    /// Where changes go, for the web UI's event socket.
    pub fn changes(&self) -> broadcast::Sender<Change> {
        self.changes.clone()
    }

    /// The web UI is up: `ui_link` hands out sign-in links to it.
    pub fn set_ui(&mut self, ui: Arc<UiAuth>) {
        self.ui = Some(ui);
    }

    /// Tells the web UI what changed. Nobody listening is fine.
    fn changed(&self, changes: &[Change]) {
        for change in changes {
            let _ = self.changes.send(change.clone());
        }
    }

    pub fn tick_interval(&self) -> std::time::Duration {
        self.host.tick()
    }

    /// Re-reads the config files, and loads them if they changed.
    fn refresh_config(&mut self) {
        match config::read_sources(&self.paths.config_dir, &self.paths.home) {
            Ok(files) if files == self.config.files => {}
            Ok(files) => {
                match config::load(&self.paths.config_dir, &self.paths.home, &files, None) {
                    Ok(loaded) => {
                        let device = crate::device_id(&loaded.config);
                        if &device != self.shared.device() {
                            match open_shared(&self.paths, device) {
                                Ok(shared) => self.shared = shared,
                                Err(failure) => eprintln!("{}", failure.one_line()),
                            }
                        }
                        self.config.loaded = Some(Arc::new(loaded));
                        self.config.problem = None;
                        crate::secrets_ops::sync_provider_tokens(
                            &self.secrets,
                            self.config.loaded.as_deref(),
                        );
                    }
                    Err(problem) => {
                        eprintln!("config: {}", problem.one_line());
                        self.config.problem = Some(problem);
                    }
                }
                self.config.files = files;
                self.changed(&[Change::Config, Change::Status, Change::Destinations]);
            }
            Err(problem) => {
                if !self.config.files.is_empty() || self.config.problem.is_none() {
                    self.changed(&[Change::Config, Change::Status]);
                }
                self.config.files.clear();
                self.config.problem = Some(problem);
            }
        }
    }

    pub fn handle(&mut self, msg: CoreMsg) {
        match msg {
            CoreMsg::Request { request, reply } => {
                self.refresh_config();
                self.request(request, &reply);
            }
            CoreMsg::Progress { job, progress } => {
                if let Some(followers) = self.followers.get_mut(&job) {
                    followers.retain(|f| !f.is_closed());
                }
                for follower in self.followers.get(&job).into_iter().flatten() {
                    let _ = follower.send(Reply::Event(Event::Progress {
                        job,
                        progress: progress.clone(),
                    }));
                }
                self.changed(&[Change::Progress {
                    job,
                    progress: progress.clone(),
                }]);
                self.progress.insert(job, progress);
            }
            CoreMsg::Finished { job, result } => {
                self.finished(job, result);
                self.changed(&[Change::Queue, Change::Status]);
                // The run is in the catalog: publish it.
                self.start_records(Vec::new());
            }
            CoreMsg::Records(report) => self.records_done(*report),
            CoreMsg::Download { of, start, out } => {
                let paths = self.paths.clone();
                let secrets = Arc::clone(&self.secrets);
                std::thread::spawn(move || match ops::dumping(&paths, &secrets, &of) {
                    Err(failure) => {
                        let _ = start.send(Err(failure));
                    }
                    Ok(dumping) => {
                        if start
                            .send(Ok((dumping.format(), dumping.file_name())))
                            .is_ok()
                            && let Err(err) =
                                dumping.write_to(crate::web::ChannelWriter::new(out.clone()))
                        {
                            // The browser sees the download fail, not end
                            // early as if it were whole.
                            let failure = crate::failure(format!("can't dump `{}`", of.path), &err);
                            let _ = out.blocking_send(Err(failure));
                        }
                    }
                });
            }
        }
        self.start_jobs();
    }

    /// Whether this device knows where its own records are, so the next
    /// one it writes follows on. Until then, jobs wait.
    fn knows_own_records(&self) -> bool {
        matches!(self.shared.position(self.shared.device()), Ok(Some(_)))
    }

    /// Starts a pass over the destinations' records, or another one after
    /// the one running. `waiting` get its report.
    fn start_records(&mut self, waiting: Vec<Replier>) {
        if self.records.running {
            self.records.again = true;
            self.records.next_waiting.extend(waiting);
            return;
        }
        let Some(loaded) = self.config.loaded.clone() else {
            let failure = self
                .config
                .problem
                .clone()
                .unwrap_or_else(|| Failure::new("the config hasn't been read yet"));
            for reply in waiting {
                fail(&reply, failure.clone());
            }
            return;
        };
        let key = match crate::device_key(&self.paths.config_dir) {
            Ok(key) => key,
            Err(failure) => {
                eprintln!("{}", failure.one_line());
                for reply in waiting {
                    fail(&reply, failure.clone());
                }
                return;
            }
        };
        let pass = RecordsPass {
            device: self.shared.device().clone(),
            key,
            now: self.host.now(),
            data_dir: self.paths.data_dir.clone(),
            config_dir: self.paths.config_dir.clone(),
            home: self.paths.home.clone(),
            destinations: loaded
                .config
                .destination
                .iter()
                .map(|(id, config)| (id.clone(), config.clone()))
                .collect(),
            secrets: Arc::clone(&self.secrets),
            cache: self.records.cache.take().unwrap_or_default(),
        };
        self.records.running = true;
        self.records.waiting = waiting;
        let to_core = self.to_core.clone();
        std::thread::spawn(move || {
            let report = records::run(pass);
            let _ = to_core.send(CoreMsg::Records(Box::new(report)));
        });
    }

    fn records_done(&mut self, report: RecordsReport) {
        self.records.running = false;
        self.records.cache = Some(report.cache);
        self.records.due = Some(UnixTime::from_secs(
            self.host.now().as_secs() + RECORDS_EVERY,
        ));
        let mut problems = Vec::new();
        if let Some(problem) = &report.settings {
            problems.push(format!("settings: {}", problem.one_line()));
        }
        for sync in &report.destinations {
            if let Some(problem) = &sync.problem {
                problems.push(format!("records: {}", problem.one_line()));
            }
            for device in &sync.devices {
                if let Some(problem) = &device.problem {
                    problems.push(format!(
                        "records: device `{}` in `{}`: {problem}",
                        device.device, sync.destination
                    ));
                }
            }
        }
        // Tell the web UI only about passes that changed something: a new
        // computer with no destination makes one every tick.
        let changed = problems != self.records.problems
            || report
                .destinations
                .iter()
                .any(|d| d.published > 0 || d.devices.iter().any(|device| device.applied > 0));
        if changed {
            self.changed(&[Change::Devices, Change::Status]);
        }
        // Said once, not every pass.
        if problems != self.records.problems {
            for problem in &problems {
                eprintln!("{problem}");
            }
            self.records.problems = problems;
        }
        for reply in std::mem::take(&mut self.records.waiting) {
            done(
                &reply,
                Response::Synced {
                    destinations: report.destinations.clone(),
                },
            );
        }
        if std::mem::take(&mut self.records.again) {
            let waiting = std::mem::take(&mut self.records.next_waiting);
            self.start_records(waiting);
        }
    }

    /// Queues the plans that are due, and starts what can start.
    pub fn tick(&mut self) {
        self.refresh_config();
        let records_due = self.records.due.is_none_or(|due| self.host.now() >= due);
        if !self.records.running && (records_due || !self.knows_own_records()) {
            self.start_records(Vec::new());
        }
        let Some(loaded) = self.config.loaded.clone() else {
            return;
        };
        let now = self.host.now();
        let tz = self.host.time_zone();
        for (plan, config) in &loaded.config.plan {
            let kind = JobKind::Run { plan: plan.clone() };
            if self.queue.has(&kind) {
                continue;
            }
            let history = match self.plan_status(plan) {
                Ok(status) => status.history,
                Err(failure) => {
                    eprintln!("{}", failure.one_line());
                    continue;
                }
            };
            if next_run(config.schedule, history, &tz).is_due(now) {
                match self.enqueue(kind, config.priority) {
                    Ok(_) => self.changed(&[Change::Queue, Change::Status]),
                    Err(failure) => eprintln!("{}", failure.one_line()),
                }
            }
        }
        self.queue_receives(now);
        self.queue_checks(now);
        self.notify_alerts();
        self.start_jobs();
    }

    /// This device's status of `plan`.
    fn plan_status(&self, plan: &PlanId) -> Result<PlanStatus, Failure> {
        self.shared
            .plan_status(self.shared.device(), plan)
            .map_err(|e| shared_failed(&e))
    }

    fn enqueue(&mut self, kind: JobKind, priority: JobPriority) -> Result<(Job, bool), Failure> {
        if let Some(existing) = self.queue.coalesced(&kind) {
            let job = self
                .queue
                .waiting()
                .find(|(j, _)| j.id == existing)
                .map(|(j, _)| j.clone())
                .ok_or_else(|| Failure::new("the queue lost a job"))?;
            return Ok((job, true));
        }
        let now = self.host.now();
        let job = self
            .store
            .add_job(&kind, priority, now)
            .map_err(|e| store_failed(&e))?;
        let pushed = self.queue.push(job.clone());
        debug_assert_eq!(pushed, Pushed::Added);
        self.save_queue();
        Ok((job, false))
    }

    fn save_queue(&mut self) {
        if let Err(err) = self.store.save_queue(&self.queue) {
            eprintln!("{}", store_failed(&err).one_line());
        }
    }

    fn loaded(&self) -> Result<Arc<Loaded>, Failure> {
        self.config.loaded.clone().ok_or_else(|| {
            self.config
                .problem
                .clone()
                .unwrap_or_else(|| Failure::new("the config hasn't been read yet"))
        })
    }

    /// The destination a job uses, so two jobs never write to one at once.
    fn destination_of(loaded: Option<&Loaded>, job: &Job) -> Option<DestinationId> {
        match &job.kind {
            JobKind::Run { plan } | JobKind::Cleanup { plan, .. } => loaded
                .and_then(|l| l.config.plan.get(plan))
                .map(|p| p.destination.clone()),
            JobKind::Restore { destination, .. } | JobKind::Receive { destination, .. } => {
                destination.clone()
            }
            JobKind::Check { destination, .. } => Some(destination.clone()),
        }
    }

    fn unmet_for(loaded: Option<&Loaded>, conditions: Conditions, job: &Job) -> Option<Unmet> {
        if let Some(l) = loaded {
            let waiting = match &job.kind {
                JobKind::Run { plan } | JobKind::Cleanup { plan, .. } => {
                    crate::volume::plan_waits(&l.config, plan)
                }
                JobKind::Check { destination, .. } => l
                    .config
                    .destination
                    .get(destination)
                    .and_then(|d| d.volume.as_ref())
                    .is_some_and(crate::volume::absent),
                _ => false,
            };
            if waiting {
                return Some(Unmet::Disconnected);
            }
        }
        match &job.kind {
            JobKind::Run { plan } | JobKind::Cleanup { plan, .. } => loaded
                .and_then(|l| l.config.plan.get(plan))
                .and_then(|p| p.when.unmet(conditions)),
            // Getting files back doesn't wait, and a check reads little
            // without `read_data`.
            JobKind::Restore { .. } | JobKind::Receive { .. } | JobKind::Check { .. } => None,
        }
    }

    fn start_jobs(&mut self) {
        if !self.knows_own_records() {
            return;
        }
        let conditions = self.host.conditions();
        let now = self.host.now();
        let mut changed = false;
        loop {
            let loaded = self.config.loaded.clone();
            let started = self
                .queue
                .start_next(
                    |job| Self::destination_of(loaded.as_deref(), job),
                    |job| Self::unmet_for(loaded.as_deref(), conditions, job),
                )
                .cloned();
            let Some(job) = started else { break };
            changed = true;
            if let Err(err) = self.store.job_started(job.id, now) {
                eprintln!("{}", store_failed(&err).one_line());
            }
            for follower in self.followers.get(&job.id).into_iter().flatten() {
                let _ = follower.send(Reply::Event(Event::Started { job: job.id }));
            }
            match self.order(&job, now) {
                Ok(order) => self.runner.start(order, self.to_core.clone()),
                Err(failure) => self.finished(job.id, Err(failure)),
            }
        }
        if changed {
            self.save_queue();
            self.changed(&[Change::Queue, Change::Status]);
        }
    }

    fn order(&self, job: &Job, now: UnixTime) -> Result<WorkOrder, Failure> {
        let loaded = self.loaded()?;
        if let JobKind::Receive { destination, .. } = &job.kind {
            // A receive may read from any destination the other device's
            // plans go to, with the read key that device sealed for this
            // one: every destination's secrets go with it.
            let destination = destination
                .clone()
                .or_else(|| loaded.config.destination.keys().next().cloned())
                .ok_or_else(|| Failure::new("there is no destination to receive from"))?;
            let mut storage_secrets = Vec::new();
            for dest in loaded.config.destination.values() {
                if let Ok(storage) = dest.storage(&self.paths.home) {
                    storage_secrets.extend(storage.secrets().into_iter().cloned());
                    if let sietch_config::Storage::Plugin(ps) = &storage
                        && let Ok(extra) = crate::plugins_ops::plugin_secret_refs(
                            &self.paths.data_dir,
                            &ps.plugin,
                            &ps.settings,
                        )
                    {
                        storage_secrets.extend(extra.into_iter().map(|(_, r)| r));
                    }
                }
            }
            return Ok(WorkOrder {
                job: job.clone(),
                device: self.shared.device().clone(),
                destination,
                password: None,
                storage_secrets,
                now,
            });
        }
        let destination =
            Self::destination_of(Some(&loaded), job).ok_or_else(|| match job.kind.plan() {
                Some(plan) => ops::unknown_plan(&loaded.config, plan),
                None => Failure::new("the job has no destination"),
            })?;
        let dest = loaded.config.destination.get(&destination).ok_or_else(|| {
            Failure::new(format!("there is no destination `{destination}` any more"))
        })?;
        let mut storage_secrets: Vec<_> = dest
            .storage(&self.paths.home)
            .map(|storage| storage.secrets().into_iter().cloned().collect())
            .unwrap_or_default();
        if let Ok(sietch_config::Storage::Plugin(ps)) = dest.storage(&self.paths.home)
            && let Ok(extra) = crate::plugins_ops::plugin_secret_refs(
                &self.paths.data_dir,
                &ps.plugin,
                &ps.settings,
            )
        {
            storage_secrets.extend(extra.into_iter().map(|(_, r)| r));
        }
        Ok(WorkOrder {
            job: job.clone(),
            device: self.shared.device().clone(),
            destination,
            password: dest.password.clone(),
            storage_secrets,
            now,
        })
    }

    fn finished(&mut self, id: JobId, result: Result<JobResult, Failure>) {
        let cancelling = self
            .queue
            .running()
            .any(|(job, cancelling)| job.id == id && cancelling);
        let Some(job) = self.queue.finish(id) else {
            return;
        };
        self.progress.remove(&id);
        let now = self.host.now();
        let run = match &result {
            Ok(JobResult::Run(summary)) => summary.run,
            _ => None,
        };
        match &job.kind {
            JobKind::Receive { receive, .. } => {
                self.receive_finished(receive, &result, cancelling);
            }
            JobKind::Check { destination, .. } => {
                self.check_finished(destination, &result, cancelling);
            }
            _ => {}
        }
        let plan_outcome = match &result {
            _ if cancelling => PlanOutcome::Cancelled,
            Ok(_) => PlanOutcome::Succeeded,
            Err(failure) => PlanOutcome::Failed(failure.clone()),
        };
        let outcome = match result {
            _ if cancelling => Outcome::Cancelled,
            Ok(result) => {
                let summary = serde_json::to_value(&result).unwrap_or_default();
                if result.is_incomplete() {
                    Outcome::Incomplete { summary }
                } else {
                    Outcome::Succeeded { summary }
                }
            }
            Err(failure) => Outcome::Failed {
                error: serde_json::to_string(&failure).unwrap_or(failure.message),
            },
        };
        if let Err(err) = self.store.job_finished(id, now, &outcome) {
            eprintln!("{}", store_failed(&err).one_line());
        }
        let succeeded = matches!(
            outcome,
            Outcome::Succeeded { .. } | Outcome::Incomplete { .. }
        );
        match &job.kind {
            JobKind::Run { plan } => {
                let started = self
                    .store
                    .job(id)
                    .ok()
                    .flatten()
                    .and_then(|r| r.started_at)
                    .unwrap_or(now);
                if let Err(err) = self.shared.commit(now, |writer| {
                    writer.plan_ran(plan, started, &plan_outcome, run)
                }) {
                    eprintln!("{}", shared_failed(&err).one_line());
                }
                self.ping(plan, &plan_outcome);
                let config = self
                    .config
                    .loaded
                    .as_ref()
                    .and_then(|l| l.config.plan.get(plan).cloned());
                let last_cleanup = self.plan_status(plan).ok().and_then(|s| s.last_cleanup);
                if succeeded
                    && let Some(config) = config
                    && config.retention.is_some()
                    && cleanup_due(last_cleanup, now)
                {
                    let cleanup = JobKind::Cleanup {
                        plan: plan.clone(),
                        dry_run: false,
                    };
                    if let Err(failure) = self.enqueue(cleanup, config.priority) {
                        eprintln!("{}", failure.one_line());
                    }
                }
            }
            JobKind::Cleanup {
                plan,
                dry_run: false,
            } if succeeded => {
                if let Err(err) = self
                    .shared
                    .commit(now, |writer| writer.plan_cleaned_up(plan, now))
                {
                    eprintln!("{}", shared_failed(&err).one_line());
                }
            }
            JobKind::Cleanup { .. }
            | JobKind::Restore { .. }
            | JobKind::Receive { .. }
            | JobKind::Check { .. } => {}
        }
        self.notify_alerts();
        self.notify_finished(id);
    }

    fn notify_finished(&mut self, id: JobId) {
        let Some(followers) = self.followers.remove(&id) else {
            return;
        };
        match self.view(id) {
            Ok(Some(job)) => {
                for follower in followers {
                    done(&follower, Response::Finished { job: job.clone() });
                }
            }
            Ok(None) => {}
            Err(failure) => {
                for follower in followers {
                    fail(&follower, failure.clone());
                }
            }
        }
    }

    /// A job as clients see it.
    fn job_view(&self, record: JobRecord) -> JobView {
        let loaded = self.config.loaded.clone();
        let conditions = self.host.conditions();
        let mut position = None;
        let mut blocked = None;
        let mut cancelling = false;
        if record.state == JobState::Waiting
            && let Some((job, at)) = self.queue.waiting().find(|(j, _)| j.id == record.id)
        {
            position = Some(at);
            blocked = Some(self.queue.blocked(
                job,
                |j| Self::destination_of(loaded.as_deref(), j),
                |j| Self::unmet_for(loaded.as_deref(), conditions, j),
            ));
        }
        if record.state == JobState::Running {
            cancelling = self
                .queue
                .running()
                .any(|(job, c)| job.id == record.id && c);
        }
        let error = record.error.map(|text| {
            serde_json::from_str::<Failure>(&text).unwrap_or_else(|_| Failure::new(text))
        });
        let result = record
            .summary
            .and_then(|summary| serde_json::from_value(summary).ok());
        JobView {
            id: record.id,
            progress: self.progress.get(&record.id).cloned(),
            kind: record.kind,
            priority: record.priority,
            queued_as: record.queued_as,
            state: record.state,
            position,
            blocked,
            interrupted: record.interrupted,
            cancelling,
            created_at: record.created_at,
            started_at: record.started_at,
            finished_at: record.finished_at,
            result,
            error,
        }
    }

    fn view(&self, id: JobId) -> Result<Option<JobView>, Failure> {
        let record = self.store.job(id).map_err(|e| store_failed(&e))?;
        Ok(record.map(|r| self.job_view(r)))
    }

    fn views(&self, ids: impl Iterator<Item = JobId>) -> Result<Vec<JobView>, Failure> {
        let mut views = Vec::new();
        for id in ids {
            views.extend(self.view(id)?);
        }
        Ok(views)
    }

    fn queue_view(&self) -> Result<QueueView, Failure> {
        let running = self.views(self.queue.running().map(|(j, _)| j.id))?;
        let waiting = self.views(self.queue.waiting().map(|(j, _)| j.id))?;
        let finished = self
            .store
            .finished_jobs(FINISHED_SHOWN)
            .map_err(|e| store_failed(&e))?
            .into_iter()
            .map(|record| self.job_view(record))
            .collect();
        Ok(QueueView {
            paused: self.queue.is_paused(),
            running,
            waiting,
            finished,
        })
    }

    fn status(&self) -> Result<StatusView, Failure> {
        let tz = self.host.time_zone();
        let now = self.host.now();
        let mut plans = Vec::new();
        if let Some(loaded) = &self.config.loaded {
            for (plan, config) in &loaded.config.plan {
                let record = self.plan_status(plan)?;
                let kind = JobKind::Run { plan: plan.clone() };
                let current = self
                    .queue
                    .running()
                    .map(|(j, _)| j)
                    .chain(self.queue.waiting().map(|(j, _)| j))
                    .find(|j| j.kind == kind)
                    .map(|j| j.id);
                let job = match current {
                    Some(id) => self.view(id)?,
                    None => None,
                };
                let last_error = record.error.clone();
                let disconnected = crate::volume::plan_waits(&loaded.config, plan);
                plans.push(PlanView {
                    disconnected,
                    plan: plan.clone(),
                    destination: config.destination.clone(),
                    schedule: config.schedule.to_string(),
                    last_attempt: record.history.last_attempt,
                    last_success: record.last_success,
                    failures: record.history.failures,
                    next: next_run(config.schedule, record.history, &tz),
                    job,
                    last_error,
                    stale: !disconnected
                        && plan_is_stale(config.schedule, record.last_success, &tz, now),
                });
            }
        }
        Ok(StatusView {
            now,
            device: self.shared.device().clone(),
            reading_own_records: !self.knows_own_records(),
            other_device: false,
            seen_at: None,
            stale: false,
            paused: self.queue.is_paused(),
            conditions: self.host.conditions(),
            plans,
            config_problem: self.config.problem.clone(),
        })
    }

    /// Checks a job asked for, filling in what it leaves out, and the
    /// priority it gets unless one is asked for.
    fn checked(&self, kind: JobKind) -> Result<(JobKind, JobPriority), Failure> {
        let loaded = self.loaded()?;
        let config = &loaded.config;
        let plan_of = |plan: &PlanId| {
            config
                .plan
                .get(plan)
                .ok_or_else(|| ops::unknown_plan(config, plan))
        };
        match kind {
            JobKind::Run { ref plan } => Ok((kind.clone(), plan_of(plan)?.priority)),
            JobKind::Cleanup { ref plan, .. } => {
                let plan_config = plan_of(plan)?;
                if plan_config.retention.is_none() {
                    return Err(Failure::new(format!(
                        "plan `{plan}` has no retention, so cleanup would remove nothing; add \
                         one, like `retention = {{ daily = 7, weekly = 4 }}`"
                    )));
                }
                Ok((kind.clone(), plan_config.priority))
            }
            JobKind::Restore {
                snapshot,
                device,
                plan,
                destination,
                paths,
                to,
                overwrite,
                flat,
            } => {
                // Another device's plans are in the settings it published.
                let plan_destination = |plan: &PlanId| match &device {
                    Some(other) if other != self.shared.device() => self
                        .device_config(other)
                        .and_then(|theirs| theirs.plan.get(plan).map(|p| p.destination.clone()))
                        .ok_or_else(|| {
                            Failure::new(format!(
                                "`{other}` hasn't published a plan `{plan}`: say which \
                                 destination to restore from, with --dest"
                            ))
                        }),
                    _ => Ok(plan_of(plan)?.destination.clone()),
                };
                let destination = match (destination, &plan) {
                    (Some(dest), _) => dest,
                    (None, Some(plan)) => plan_destination(plan)?,
                    (None, None) if config.destination.len() == 1 => {
                        config.destination.keys().next().cloned().expect("one")
                    }
                    (None, None) => {
                        return Err(Failure::new(
                            "say which destination to restore from, with --dest or --plan",
                        ));
                    }
                };
                if !config.destination.contains_key(&destination) {
                    return Err(Failure::new(format!(
                        "there is no destination `{destination}`"
                    )));
                }
                let to = match to.strip_prefix("~/") {
                    Some(below) => format!("{}/{below}", self.paths.home),
                    None => to,
                };
                if !std::path::Path::new(&to).is_absolute() {
                    return Err(Failure::new(format!(
                        "the folder to restore into must be absolute, not `{to}`"
                    )));
                }
                Ok((
                    JobKind::Restore {
                        snapshot,
                        device: device.filter(|device| device != self.shared.device()),
                        plan,
                        destination: Some(destination),
                        paths,
                        to,
                        overwrite,
                        flat,
                    },
                    JobPriority::Urgent,
                ))
            }
            JobKind::Check {
                ref destination, ..
            } => {
                if !config.destination.contains_key(destination) {
                    return Err(Failure::new(format!(
                        "there is no destination `{destination}`"
                    )));
                }
                Ok((kind.clone(), JobPriority::Normal))
            }
            JobKind::Receive { receive, .. } => {
                // A receive taken out of the config still runs, to remove
                // the copies it left.
                let from = match loaded.receive(&receive) {
                    Some(rule) => rule.spec.from.clone(),
                    None => {
                        let failed = |e: sietch_store::SharedError| shared_failed(&e);
                        if !self
                            .shared
                            .receive_names()
                            .map_err(failed)?
                            .contains(&receive)
                        {
                            return Err(Failure::new(format!(
                                "there is no receive `{receive}`; `sietch receive ls` lists them"
                            )));
                        }
                        self.shared
                            .receive_status(&receive)
                            .map_err(failed)?
                            .map_or_else(|| self.shared.device().clone(), |status| status.device)
                    }
                };
                let destination = self.receive_destination(&from);
                Ok((
                    JobKind::Receive {
                        receive,
                        destination,
                    },
                    JobPriority::Urgent,
                ))
            }
        }
    }

    fn follow(&mut self, id: JobId, reply: &Replier) -> Result<(), Failure> {
        let view = self
            .view(id)?
            .ok_or_else(|| Failure::new(format!("there's no job {id}")))?;
        if view.state.is_finished() {
            done(reply, Response::Finished { job: view });
        } else {
            if view.state == JobState::Running {
                let _ = reply.send(Reply::Event(Event::Started { job: id }));
            }
            self.followers.entry(id).or_default().push(reply.clone());
        }
        Ok(())
    }

    /// Answers a request. Quick ones are answered here; ones that wait for
    /// a job are answered when it ends; slow ones on a thread of their own.
    fn request(&mut self, request: Request, reply: &Replier) {
        let changes = request_changes(&request);
        let result = self.answer(request, reply);
        if result.is_ok() {
            self.changed(changes);
        }
        match result {
            Ok(Some(response)) => done(reply, response),
            Ok(None) => {}
            Err(failure) => fail(reply, failure),
        }
    }

    fn queue_changed(&mut self) -> Result<Option<Response>, Failure> {
        self.save_queue();
        self.queue_view().map(|q| Some(Response::Queue(q)))
    }

    fn answer(&mut self, request: Request, reply: &Replier) -> Result<Option<Response>, Failure> {
        let queue_failed = |err: sietch_sched::QueueError| Failure::new(err.to_string());
        match request {
            Request::Status { device } => match self.other_device(device) {
                None => self.status(),
                Some(device) => self.remote_status(device),
            }
            .map(|s| Some(Response::Status(s))),
            Request::Queue => self.queue_view().map(|q| Some(Response::Queue(q))),
            Request::Enqueue {
                job,
                priority,
                wait,
            } => {
                let (kind, own) = self.checked(job)?;
                let (job, already_waiting) = self.enqueue(kind, priority.unwrap_or(own))?;
                if !self.knows_own_records() && !self.records.running {
                    self.start_records(Vec::new());
                }
                if wait {
                    let _ = reply.send(Reply::Event(Event::Queued {
                        job: job.id,
                        already_waiting,
                    }));
                    self.follow(job.id, reply)?;
                    return Ok(None);
                }
                let view = self
                    .view(job.id)?
                    .ok_or_else(|| Failure::new("the queue lost a job"))?;
                Ok(Some(Response::Queued {
                    job: view,
                    already_waiting,
                }))
            }
            Request::Wait { job } => self.follow(job, reply).map(|()| None),
            Request::Move { job, to } => {
                self.queue.move_job(job, to).map_err(queue_failed)?;
                self.queue_changed()
            }
            Request::Prioritize { job, priority } => {
                self.queue
                    .set_priority(job, priority)
                    .map_err(queue_failed)?;
                self.queue_changed()
            }
            Request::Cancel { job } => {
                match self.queue.cancel(job).map_err(queue_failed)? {
                    Cancelled::Running => self.runner.cancel(job),
                    Cancelled::Waiting(_) => {
                        let now = self.host.now();
                        self.store
                            .job_finished(job, now, &Outcome::Cancelled)
                            .map_err(|e| store_failed(&e))?;
                        self.notify_finished(job);
                    }
                }
                self.queue_changed()
            }
            Request::Retry { job } => {
                let record = self
                    .store
                    .job(job)
                    .map_err(|e| store_failed(&e))?
                    .ok_or_else(|| Failure::new(format!("there's no job {job}")))?;
                if !record.state.is_finished() {
                    return Err(Failure::new(format!(
                        "job {job} is {}; only a finished job can be retried",
                        record.state
                    )));
                }
                let (kind, _) = self.checked(record.kind)?;
                let (job, already_waiting) = self.enqueue(kind, record.queued_as)?;
                let view = self
                    .view(job.id)?
                    .ok_or_else(|| Failure::new("the queue lost a job"))?;
                Ok(Some(Response::Queued {
                    job: view,
                    already_waiting,
                }))
            }
            Request::Pause => {
                self.queue.set_paused(true);
                self.queue_changed()
            }
            Request::Resume => {
                self.queue.set_paused(false);
                self.queue_changed()
            }
            Request::DestList => {
                let secrets = Arc::clone(&self.secrets);
                self.off_core(reply, move |paths| ops::dest_list(paths, &secrets))
            }
            Request::DestInit {
                destination,
                new_chunker_params,
            } => {
                let secrets = Arc::clone(&self.secrets);
                let to_core = self.to_core.clone();
                self.off_core_changing(reply, &[Change::Destinations], move |paths| {
                    let response =
                        ops::dest_init(paths, &secrets, &destination, new_chunker_params)?;
                    // A new repository can take this device's records.
                    let (reply, _) = mpsc::unbounded_channel();
                    let _ = to_core.send(CoreMsg::Request {
                        request: Request::Sync,
                        reply,
                    });
                    Ok(response)
                })
            }
            Request::DestAdd {
                destination,
                plugin,
                settings,
                password,
            } => {
                let now = self.host.now();
                self.off_core_changing(reply, DEST_CHANGES, move |paths| {
                    ops::dest_add(
                        paths,
                        &destination,
                        plugin.as_str(),
                        &settings,
                        password.as_ref(),
                        now,
                    )
                })
            }
            Request::DestRemove { destination } => {
                let now = self.host.now();
                self.off_core_changing(reply, DEST_CHANGES, move |paths| {
                    ops::dest_remove(paths, &destination, now)
                })
            }
            Request::Snapshots {
                plan,
                destination,
                device,
            } => {
                let secrets = Arc::clone(&self.secrets);
                self.off_core(reply, move |paths| {
                    ops::snapshots(
                        paths,
                        &secrets,
                        plan.as_ref(),
                        destination.as_ref(),
                        device.as_ref(),
                    )
                })
            }
            Request::DestPassword {
                destination,
                device,
            } => {
                let secrets = Arc::clone(&self.secrets);
                self.off_core(reply, move |paths| {
                    ops::dest_password(paths, &secrets, &destination, device.as_ref())
                })
            }
            Request::Sync => {
                self.start_records(vec![reply.clone()]);
                Ok(None)
            }
            Request::Ls {
                path,
                plan,
                device,
                run,
            } => self.listing(path, plan.as_ref(), device, run).map(Some),
            Request::Runs { plan, device } => {
                let device = device.unwrap_or_else(|| self.shared.device().clone());
                let runs = self
                    .shared
                    .runs(&device, plan.as_ref())
                    .map_err(|e| shared_failed(&e))?;
                Ok(Some(Response::Runs { device, runs }))
            }
            Request::RunRelease { run } => self.run_release(run).map(Some),
            Request::Compare {
                path,
                from,
                to,
                device,
            } => self.compare(&path, from, to, device).map(Some),
            Request::Dump {
                snapshot,
                path,
                to,
                format,
                device,
                destination,
            } => {
                let secrets = Arc::clone(&self.secrets);
                let of = ops::DumpOf {
                    snapshot,
                    path: catalog_path(&path)?,
                    format,
                    owner: device,
                    destination,
                };
                self.off_core(reply, move |paths| ops::dump(paths, &secrets, &of, &to))
            }
            Request::History { path, plan, device } => {
                self.history(&path, plan.as_ref(), device).map(Some)
            }
            Request::Invite { device } => self.invite(&device).map(Some),
            Request::Join {
                invite,
                paths,
                passwords,
            } => self.join(&invite, &paths, &passwords).map(Some),
            Request::Devices => self.devices().map(|view| Some(Response::Devices(view))),
            Request::DeviceRemove { device } => self
                .remove_device(&device)
                .map(|view| Some(Response::Devices(view))),
            Request::ConfigShow { device } => self
                .config_show(device)
                .map(|view| Some(Response::Config(view))),
            Request::ConfigSet { files, summary } => self.config_set(files, summary).map(Some),
            Request::ConfigHistory => crate::history::list(&self.paths.config_dir)
                .map(|changes| Some(Response::ConfigHistory { changes })),
            Request::ConfigRevert {
                change,
                latest_only,
            } => self
                .config_revert(change, latest_only.unwrap_or(false))
                .map(Some),
            Request::Protect {
                path,
                new_destination,
                schedule,
                plan,
                revision,
            } => self.protect(
                reply,
                &path,
                &plan,
                new_destination.as_ref(),
                schedule.as_deref(),
                revision.as_deref(),
            ),
            Request::Changes { offset, filter } => {
                let now = self.host.now();
                let client = reply.clone();
                self.off_core(reply, move |paths| {
                    ops::local::changes(paths, offset, filter, &|| client.is_closed(), now)
                })
            }
            Request::VerifyFile { path, plan } => {
                let secrets = Arc::clone(&self.secrets);
                self.off_core(reply, move |paths| {
                    ops::local::verify(paths, &secrets, &path, &plan)
                })
            }
            Request::EnrollDrive {
                mount,
                target,
                destination,
                split,
                revision,
            } => self
                .enroll_drive(
                    &mount,
                    &target,
                    destination,
                    split.as_ref(),
                    revision.as_deref(),
                )
                .map(Some),
            Request::LocalFiles { folder, offset } => {
                let now = self.host.now();
                self.off_core(reply, move |paths| {
                    ops::local::list(paths, &folder, offset, now)
                })
            }
            Request::Preview { paths, plan, files } => {
                let ctx = sietch_rules::EvalContext {
                    now: self.host.now(),
                };
                self.off_core(reply, move |dirs| {
                    ops::preview(dirs, &files, &paths, plan.as_ref(), &ctx)
                })
            }
            Request::Explain { path, files } => {
                let ctx = sietch_rules::EvalContext {
                    now: self.host.now(),
                };
                self.off_core(reply, move |paths| ops::explain(paths, &files, &path, &ctx))
            }
            Request::PlanAdd {
                plan,
                destination,
                schedule,
                folders,
            } => {
                let now = self.host.now();
                self.off_core_changing(reply, &[Change::Config, Change::Status], move |paths| {
                    ops::plan_add(paths, &plan, &destination, &schedule, &folders, now)
                })
            }
            Request::ReceiveList => self.receives().map(|view| Some(Response::Receives(view))),
            Request::ReceiveAdd {
                name,
                from,
                matcher,
                into,
            } => self.receive_add(reply, Self::receive_spec(name, from, matcher, into)),
            Request::ReceiveRemove { name, keep } => self.receive_remove(reply, name, keep),
            Request::Inbox => self.inbox().map(|view| Some(Response::Inbox(view))),
            Request::UiLink => {
                let ui = self.ui.as_ref().ok_or_else(|| {
                    Failure::new("the web UI isn't running; the daemon's log says why")
                })?;
                let landing = if self.config.problem.is_none()
                    && self.config.loaded.as_ref().is_none_or(|loaded| {
                        loaded.config.destination.is_empty() && loaded.config.plan.is_empty()
                    }) {
                    crate::web::Landing::Setup
                } else {
                    crate::web::Landing::Home
                };
                Ok(Some(Response::UiLink {
                    url: ui.link(landing)?,
                }))
            }
            Request::Doctor => {
                let now = self.host.now();
                let uptime_secs = self.started_at.elapsed().as_secs();
                let pid = std::process::id();
                let loaded = self.config.loaded.clone();
                let config_problem = self.config.problem.clone();
                self.off_core(reply, move |paths| {
                    let daemon = sietch_proto::DaemonHealth::Reachable {
                        socket: paths.socket.to_string_lossy().into_owned(),
                        uptime_secs,
                        pid,
                    };
                    Ok(Response::Doctor(crate::doctor::collect(
                        paths,
                        daemon,
                        loaded.as_deref(),
                        config_problem,
                        now,
                    )))
                })
            }
            Request::SecretsList => {
                let loaded = self.config.loaded.clone();
                self.off_core(reply, move |paths| {
                    Ok(Response::Secrets(crate::secrets_ops::list(
                        paths,
                        loaded.as_deref(),
                    )))
                })
            }
            Request::SecretSetup {
                name,
                kind,
                token,
                token_ref,
                vault,
                writable,
                make_default,
            } => {
                let secrets = Arc::clone(&self.secrets);
                let now = self.host.now();
                self.off_core_changing(reply, &[Change::Config, Change::Status], move |paths| {
                    crate::secrets_ops::setup(
                        paths,
                        &secrets,
                        now,
                        &name,
                        &kind,
                        token,
                        token_ref,
                        vault,
                        writable,
                        make_default,
                    )
                })
            }
            Request::SecretDefault { provider } => {
                let now = self.host.now();
                self.off_core_changing(reply, &[Change::Config, Change::Status], move |paths| {
                    crate::secrets_ops::set_default(paths, now, &provider)
                })
            }
            Request::SecretStore { name, value } => {
                let secrets = Arc::clone(&self.secrets);
                self.off_core_changing(reply, &[Change::Config], move |paths| {
                    crate::secrets_ops::store(paths, &secrets, &name, value)
                })
            }
            Request::SecretHealth { provider } => {
                let loaded = self.config.loaded.clone();
                let secrets = Arc::clone(&self.secrets);
                self.off_core(reply, move |paths| {
                    Ok(Response::SecretHealth(crate::secrets_ops::health(
                        paths,
                        loaded.as_deref(),
                        &secrets,
                        provider.as_deref(),
                    )))
                })
            }
            Request::SecretTest { reference } => {
                let loaded = self.config.loaded.clone();
                let secrets = Arc::clone(&self.secrets);
                self.off_core(reply, move |paths| {
                    Ok(Response::SecretTest(crate::secrets_ops::test_reference(
                        paths,
                        loaded.as_deref(),
                        &secrets,
                        &reference,
                    )))
                })
            }
            Request::SecretRemove { name, credential } => {
                let secrets = Arc::clone(&self.secrets);
                let now = self.host.now();
                self.off_core_changing(reply, &[Change::Config, Change::Status], move |paths| {
                    crate::secrets_ops::remove(paths, &secrets, now, &name, credential)
                })
            }
            Request::DestGuide { plugin } => {
                crate::onboarding::dest_guide(&self.paths, &plugin).map(Some)
            }
            Request::DestSet {
                destination,
                settings,
                password,
            } => {
                let now = self.host.now();
                self.off_core_changing(reply, DEST_CHANGES, move |paths| {
                    crate::onboarding::dest_set(paths, now, &destination, &settings, &password)
                })
            }
            Request::DestSignIn(action) => {
                let onboarding = Arc::clone(&self.onboarding);
                let loaded = self.config.loaded.clone();
                let secrets = Arc::clone(&self.secrets);
                self.off_core(reply, move |paths| {
                    onboarding
                        .handle_sign_in(loaded.as_deref(), &paths.home, &secrets, action)
                        .map(Response::SignInStatus)
                })
            }
            Request::PendingSecret(action) => {
                let onboarding = Arc::clone(&self.onboarding);
                let secrets = Arc::clone(&self.secrets);
                self.off_core(reply, move |paths| {
                    onboarding
                        .handle_pending(paths, &secrets, action)
                        .map(Response::PendingSecret)
                })
            }
            Request::RecoverySummary => {
                let device = self.shared.device().clone();
                let view = crate::onboarding::recovery_summary(
                    &device,
                    &self.paths,
                    self.config.loaded.as_deref(),
                );
                Ok(Some(Response::RecoverySummary(view)))
            }
            Request::JoinInspect { invite } => {
                let loaded = self.config.loaded.clone();
                let secrets = Arc::clone(&self.secrets);
                self.off_core(reply, move |paths| {
                    crate::onboarding::join_inspect(paths, loaded.as_deref(), &secrets, &invite)
                        .map(Response::JoinInspect)
                })
            }
            Request::PluginList => self.off_core(reply, |paths| {
                crate::plugins_ops::list(paths).map(Response::Plugins)
            }),
            Request::PluginInstall { source, dev } => {
                let now = self.host.now();
                self.off_core_changing(reply, &[Change::Config], move |paths| {
                    crate::plugins_ops::install(paths, now, &source, dev)
                        .map(Response::PluginUpdated)
                })
            }
            Request::PluginEnable {
                plugin,
                approve_grants,
                expected_grants,
            } => {
                let now = self.host.now();
                self.off_core_changing(reply, &[Change::Config, Change::Status], move |paths| {
                    crate::plugins_ops::enable(
                        paths,
                        now,
                        &plugin,
                        approve_grants,
                        expected_grants.as_ref(),
                    )
                    .map(Response::PluginUpdated)
                })
            }
            Request::PluginDisable { plugin } => {
                let now = self.host.now();
                self.off_core_changing(reply, &[Change::Config, Change::Status], move |paths| {
                    crate::plugins_ops::disable(paths, now, &plugin).map(Response::PluginUpdated)
                })
            }
            Request::PluginUpdate { plugin } => {
                let now = self.host.now();
                self.off_core_changing(reply, &[Change::Config], move |paths| {
                    crate::plugins_ops::update(paths, now, &plugin).map(Response::PluginUpdated)
                })
            }
            Request::PluginRemove { plugin } => {
                let now = self.host.now();
                self.off_core_changing(reply, &[Change::Config, Change::Status], move |paths| {
                    let (plugin, file) = crate::plugins_ops::remove(paths, now, &plugin)?;
                    Ok(Response::PluginRemoved { plugin, file })
                })
            }
            Request::PluginGuide { plugin } => crate::plugins_ops::guide(&self.paths, &plugin)
                .map(Response::PluginGuide)
                .map(Some),
            Request::PluginTest { plugin, settings } => {
                let secrets = Arc::clone(&self.secrets);
                self.off_core(reply, move |paths| {
                    crate::plugins_ops::test_plugin(paths, &secrets, &plugin, &settings)
                        .map(Response::PluginTest)
                })
            }
        }
    }

    fn listing(
        &self,
        path: Option<String>,
        plan: Option<&PlanId>,
        device: Option<DeviceId>,
        run: Option<u64>,
    ) -> Result<Response, Failure> {
        let device = device.unwrap_or_else(|| self.shared.device().clone());
        let path = catalog_path(path.as_deref().unwrap_or("/"))?;
        let entries = match run {
            None => self
                .shared
                .ls(&device, &path, plan)
                .map_err(|e| shared_failed(&e))?,
            // A run is of one plan, so `plan` adds nothing.
            Some(run) => self
                .shared
                .ls_at(&device, &path, run)
                .map_err(|e| shared_failed(&e))?
                .ok_or_else(|| no_run(&device, run))?,
        };
        Ok(Response::Listing {
            device,
            path,
            entries,
        })
    }

    /// What changed below `path` between two runs of one plan. A folder
    /// whose own version changed is left out: what changed inside it is
    /// listed.
    fn compare(
        &self,
        path: &str,
        from: u64,
        to: u64,
        device: Option<DeviceId>,
    ) -> Result<Response, Failure> {
        let device = device.unwrap_or_else(|| self.shared.device().clone());
        let path = catalog_path(path)?;
        let run = |run: u64| {
            self.shared
                .run(&device, run)
                .map_err(|e| shared_failed(&e))?
                .ok_or_else(|| no_run(&device, run))
        };
        let (from_run, to_run) = (run(from)?, run(to)?);
        if from_run.plan != to_run.plan {
            return Err(Failure::new(format!(
                "run {from} is of plan `{}` and run {to} of plan `{}`; compare two runs of one plan",
                from_run.plan, to_run.plan
            )));
        }
        let versions = |run: u64| -> Result<Vec<(String, FileVersion)>, Failure> {
            Ok(self
                .shared
                .versions_at(&device, run, &path)
                .map_err(|e| shared_failed(&e))?
                .unwrap_or_default()
                .into_iter()
                .map(|v| (v.path.clone(), v))
                .collect())
        };
        let differences = sietch_catalog::compare(versions(from)?, versions(to)?, |a, b| {
            a.since_run == b.since_run
        })
        .into_iter()
        .filter_map(|d| {
            let difference = match (&d.before, &d.after) {
                (None, _) => Difference::Added,
                (_, None) => Difference::Removed,
                (Some(before), Some(after))
                    if before.kind == FileKind::Dir && after.kind == FileKind::Dir =>
                {
                    return None;
                }
                (Some(_), Some(_)) => Difference::Changed,
            };
            Some(FileDifference {
                path: d.path,
                difference,
                before: d.before,
                after: d.after,
            })
        })
        .collect();
        Ok(Response::Compared(Comparison {
            device,
            path,
            from: from_run,
            to: to_run,
            differences,
        }))
    }

    fn history(
        &self,
        path: &str,
        plan: Option<&PlanId>,
        device: Option<DeviceId>,
    ) -> Result<Response, Failure> {
        let device = device.unwrap_or_else(|| self.shared.device().clone());
        let path = catalog_path(path)?;
        let versions = self
            .shared
            .history(&device, &path, plan)
            .map_err(|e| shared_failed(&e))?;
        Ok(Response::History {
            device,
            path,
            versions,
        })
    }

    /// As [`Self::off_core`], telling the web UI about `changes` when the
    /// work succeeds.
    fn off_core_changing(
        &self,
        reply: &Replier,
        changes: &'static [Change],
        work: impl FnOnce(&Paths) -> Result<Response, Failure> + Send + 'static,
    ) -> Result<Option<Response>, Failure> {
        let sender = self.changes.clone();
        self.off_core(reply, move |paths| {
            let response = work(paths)?;
            for change in changes {
                let _ = sender.send(change.clone());
            }
            Ok(response)
        })
    }

    /// Answers on a thread of its own, so the core keeps going.
    fn off_core(
        &self,
        reply: &Replier,
        work: impl FnOnce(&Paths) -> Result<Response, Failure> + Send + 'static,
    ) -> Result<Option<Response>, Failure> {
        let paths = self.paths.clone();
        let reply = reply.clone();
        std::thread::spawn(move || match work(&paths) {
            Ok(response) => done(&reply, response),
            Err(failure) => fail(&reply, failure),
        });
        Ok(None)
    }
}

const DEST_CHANGES: &[Change] = &[Change::Destinations, Change::Config, Change::Status];

/// What a request changes, once it has succeeded, for the web UI. Requests
/// answered off the core say so themselves when they finish.
fn request_changes(request: &Request) -> &'static [Change] {
    match request {
        Request::Enqueue { .. }
        | Request::Move { .. }
        | Request::Prioritize { .. }
        | Request::Cancel { .. }
        | Request::Retry { .. }
        | Request::Pause
        | Request::Resume => &[Change::Queue, Change::Status],
        Request::EnrollDrive { revision: None, .. } | Request::Protect { revision: None, .. } => {
            &[]
        }
        Request::EnrollDrive { .. }
        | Request::Protect { .. }
        | Request::Join { .. }
        | Request::ConfigSet { .. }
        | Request::ConfigRevert { .. } => &[
            Change::Config,
            Change::Status,
            Change::Devices,
            Change::Destinations,
        ],
        Request::Invite { .. } | Request::DeviceRemove { .. } => &[Change::Devices],
        Request::RunRelease { .. } => &[Change::Status, Change::Devices],
        Request::Status { .. }
        | Request::Queue
        | Request::Wait { .. }
        | Request::DestList
        | Request::DestInit { .. }
        | Request::DestAdd { .. }
        | Request::DestRemove { .. }
        | Request::Snapshots { .. }
        | Request::DestPassword { .. }
        | Request::Sync
        | Request::Ls { .. }
        | Request::Runs { .. }
        | Request::Compare { .. }
        | Request::Dump { .. }
        | Request::History { .. }
        | Request::Devices
        | Request::ConfigShow { .. }
        | Request::ConfigHistory
        | Request::Changes { .. }
        | Request::VerifyFile { .. }
        | Request::LocalFiles { .. }
        | Request::Preview { .. }
        | Request::Explain { .. }
        | Request::PlanAdd { .. }
        | Request::ReceiveList
        | Request::ReceiveAdd { .. }
        | Request::ReceiveRemove { .. }
        | Request::Inbox
        | Request::UiLink
        | Request::Doctor
        | Request::SecretsList
        | Request::SecretSetup { .. }
        | Request::SecretDefault { .. }
        | Request::SecretStore { .. }
        | Request::SecretHealth { .. }
        | Request::SecretTest { .. }
        | Request::SecretRemove { .. }
        | Request::DestGuide { .. }
        | Request::DestSet { .. }
        | Request::DestSignIn(_)
        | Request::PendingSecret(_)
        | Request::RecoverySummary
        | Request::JoinInspect { .. }
        | Request::PluginList
        | Request::PluginInstall { .. }
        | Request::PluginEnable { .. }
        | Request::PluginDisable { .. }
        | Request::PluginUpdate { .. }
        | Request::PluginRemove { .. }
        | Request::PluginGuide { .. }
        | Request::PluginTest { .. } => &[],
    }
}
