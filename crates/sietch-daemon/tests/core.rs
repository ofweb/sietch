//! The core on an injected clock, with a fake runner: schedules, catch-up,
//! conditions, the queue, and resuming after a crash.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use jiff::tz::TimeZone;
use sietch_daemon::{Core, CoreMsg, Host, Paths, Runner, WorkOrder};
use sietch_proto::{
    BackupSummary, Event, Failure, JobResult, JobState, JobView, QueueView, Reply, Request,
    Response, RunSummary, StatusView,
};
use sietch_sched::{Blocked, Conditions, JobKind, Move, Next, Unmet};
use sietch_secrets::{Env, Resolver};
use sietch_store::Store;
use sietch_types::{ByteSize, DestinationId, DeviceId, JobId, JobPriority, PlanId, UnixTime};
use tokio::sync::mpsc;

/// 2026-06-01 00:00 UTC, a Monday.
const T0: i64 = 1_780_272_000;
const HOUR: i64 = 3_600;
const DAY: i64 = 24 * HOUR;

#[derive(Clone, Default)]
struct World {
    now: Arc<Mutex<i64>>,
    conditions: Arc<Mutex<Conditions>>,
    started: Arc<Mutex<Vec<WorkOrder>>>,
    cancelled: Arc<Mutex<Vec<JobId>>>,
}

impl World {
    fn new() -> Self {
        let world = Self::default();
        *world.now.lock().unwrap() = T0;
        world
    }

    fn set_time(&self, secs: i64) {
        *self.now.lock().unwrap() = secs;
    }

    fn set_ac_power(&self, on: Option<bool>) {
        self.conditions.lock().unwrap().ac_power = on;
    }

    /// Plans started since the last call, in order.
    fn started(&self) -> Vec<(u64, String)> {
        self.started
            .lock()
            .unwrap()
            .drain(..)
            .map(|order| {
                let name = match &order.job.kind {
                    JobKind::Run { plan } => format!("run {plan}"),
                    JobKind::Cleanup { plan, .. } => format!("cleanup {plan}"),
                    JobKind::Restore { snapshot, .. } => format!("restore {snapshot}"),
                    JobKind::Receive { receive, .. } => format!("receive {receive}"),
                    JobKind::Check { destination, .. } => format!("check {destination}"),
                };
                (order.job.id.get(), name)
            })
            .collect()
    }
}

struct FakeHost(World);

impl Host for FakeHost {
    fn now(&self) -> UnixTime {
        UnixTime::from_secs(*self.0.now.lock().unwrap())
    }

    fn time_zone(&self) -> TimeZone {
        TimeZone::UTC
    }

    fn conditions(&self) -> Conditions {
        *self.0.conditions.lock().unwrap()
    }

    fn tick(&self) -> Duration {
        Duration::from_millis(10)
    }
}

struct FakeRunner(World);

impl Runner for FakeRunner {
    fn start(&mut self, order: WorkOrder, _: sietch_daemon::CoreSender) {
        self.0.started.lock().unwrap().push(order);
    }

    fn cancel(&mut self, job: JobId) {
        self.0.cancelled.lock().unwrap().push(job);
    }
}

const CONFIG: &str = r#"
[device]
id = "laptop"

[destination.usb]
plugin   = "local"
path     = "/mnt/usb"
password = "env://PW"

[destination.nas]
plugin   = "local"
path     = "/mnt/nas"
password = "env://PW"

[plan.hourly]
destination = "nas"
schedule    = "hourly"

[plan.nightly]
destination = "usb"
schedule    = "daily 03:00"
retention   = { daily = 7 }
when        = { ac_power = true }

[plan.photos]
destination = "usb"
schedule    = "manual"

[plan.music]
destination = "usb"
schedule    = "manual"

[plan.urgent]
destination = "usb"
schedule    = "manual"
priority    = "urgent"
"#;

struct Setup {
    _dir: tempfile::TempDir,
    paths: Paths,
    world: World,
}

impl Setup {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            config_dir: dir.path().join("config"),
            home: "/home/u".to_owned(),
            data_dir: dir.path().join("data"),
            socket: dir.path().join("sietch.sock"),
            setup: sietch_daemon::PathSetup::Custom,
        };
        std::fs::create_dir_all(&paths.config_dir).unwrap();
        std::fs::create_dir_all(&paths.data_dir).unwrap();
        std::fs::write(paths.config_dir.join("sietch.toml"), CONFIG).unwrap();
        // The device knows its records: none, it's new.
        sietch_daemon::open_shared(&paths.data_dir, DeviceId::new("laptop").unwrap())
            .unwrap()
            .start_new_device()
            .unwrap();
        Self {
            _dir: dir,
            paths,
            world: World::new(),
        }
    }

    fn db(&self) -> std::path::PathBuf {
        self.paths.data_dir.join("local.db")
    }

    fn core(&self) -> Core<FakeHost, FakeRunner> {
        let (to_core, _messages) = mpsc::unbounded_channel();
        Core::new(
            FakeHost(self.world.clone()),
            FakeRunner(self.world.clone()),
            Store::open(&self.db()).unwrap(),
            self.paths.clone(),
            Arc::new(Resolver::new(Env::process())),
            to_core,
            2,
        )
        .unwrap()
    }
}

fn ask(core: &mut Core<FakeHost, FakeRunner>, request: Request) -> Vec<Reply> {
    let (reply, mut replies) = mpsc::unbounded_channel();
    core.handle(CoreMsg::Request { request, reply });
    let mut all = Vec::new();
    while let Ok(reply) = replies.try_recv() {
        all.push(reply);
    }
    all
}

fn answer(core: &mut Core<FakeHost, FakeRunner>, request: Request) -> Response {
    match ask(core, request).pop() {
        Some(Reply::Done(response)) => *response,
        other => panic!("expected a response, got {other:?}"),
    }
}

fn status(core: &mut Core<FakeHost, FakeRunner>) -> StatusView {
    match answer(core, Request::Status { device: None }) {
        Response::Status(status) => status,
        other => panic!("{other:?}"),
    }
}

fn queue(core: &mut Core<FakeHost, FakeRunner>) -> QueueView {
    match answer(core, Request::Queue) {
        Response::Queue(queue) => queue,
        other => panic!("{other:?}"),
    }
}

fn plan(name: &str) -> PlanId {
    PlanId::new(name).unwrap()
}

fn run(name: &str) -> JobKind {
    JobKind::Run { plan: plan(name) }
}

fn summary(name: &str) -> JobResult {
    JobResult::Run(RunSummary {
        plan: plan(name),
        destination: DestinationId::new("usb").unwrap(),
        backup: BackupSummary {
            snapshot: "abc".into(),
            parent: None,
            host: "laptop".into(),
            paths: vec!["/home/u".into()],
            files_new: 1,
            files_changed: 0,
            files_unmodified: 0,
            dirs: 1,
            files_read: 1,
            bytes_read: ByteSize::from_bytes(1),
            data_added: ByteSize::from_bytes(1),
            vanished: 0,
            errors: 0,
        },
        run: None,
        held: None,
        unreadable: Vec::new(),
    })
}

fn finish(core: &mut Core<FakeHost, FakeRunner>, id: u64, result: Result<JobResult, Failure>) {
    core.handle(CoreMsg::Finished {
        job: JobId::new(id),
        result,
    });
}

fn plan_view<'a>(status: &'a StatusView, name: &str) -> &'a sietch_proto::PlanView {
    status
        .plans
        .iter()
        .find(|p| p.plan.as_str() == name)
        .unwrap()
}

fn names(jobs: &[JobView]) -> Vec<String> {
    jobs.iter()
        .map(|j| match &j.kind {
            JobKind::Run { plan } => plan.to_string(),
            other => format!("{other:?}"),
        })
        .collect()
}

#[test]
fn plans_run_on_schedule_and_catch_up_once_after_sleep() {
    let setup = Setup::new();
    let world = &setup.world;
    let mut core = setup.core();

    // Plans that never ran are due at once; manual ones never are.
    core.tick();
    assert_eq!(
        world.started(),
        [(1, "run hourly".into()), (2, "run nightly".into())]
    );
    finish(&mut core, 1, Ok(summary("hourly")));
    finish(&mut core, 2, Ok(summary("nightly")));
    // A successful run of a plan with a retention is followed by a cleanup.
    assert_eq!(world.started(), [(3, "cleanup nightly".into())]);
    finish(
        &mut core,
        3,
        Ok(JobResult::Cleanup(sietch_proto::PlanCleanup {
            plan: plan("nightly"),
            destination: DestinationId::new("usb").unwrap(),
            retention: sietch_types::Retention {
                daily: Some(7),
                ..Default::default()
            },
            cleanup: sietch_proto::CleanupSummary {
                kept: vec![],
                removed: vec![],
                held: vec![],
                marked: ByteSize::from_bytes(0),
                deleted: ByteSize::from_bytes(0),
                dry_run: false,
            },
        })),
    );

    let status = status(&mut core);
    assert_eq!(
        plan_view(&status, "hourly").next,
        Next::At(UnixTime::from_secs(T0 + HOUR))
    );
    assert_eq!(
        plan_view(&status, "nightly").next,
        Next::At(UnixTime::from_secs(T0 + 3 * HOUR))
    );
    assert_eq!(plan_view(&status, "photos").next, Next::Manual);
    assert_eq!(
        plan_view(&status, "hourly").last_success,
        Some(UnixTime::from_secs(T0))
    );

    // Not due yet.
    world.set_time(T0 + HOUR - 1);
    core.tick();
    assert!(world.started().is_empty());

    // On schedule.
    world.set_time(T0 + HOUR);
    core.tick();
    core.tick();
    assert_eq!(world.started(), [(4, "run hourly".into())]);
    finish(&mut core, 4, Ok(summary("hourly")));

    // Asleep for three days: each plan runs once on waking, not once per
    // missed run, and the cleanup follows again a day later.
    world.set_time(T0 + 3 * DAY + 10 * HOUR);
    core.tick();
    core.tick();
    assert_eq!(
        world.started(),
        [(5, "run hourly".into()), (6, "run nightly".into())]
    );
    finish(&mut core, 5, Ok(summary("hourly")));
    finish(&mut core, 6, Ok(summary("nightly")));
    assert_eq!(world.started(), [(7, "cleanup nightly".into())]);
    core.tick();
    assert!(world.started().is_empty());
}

#[test]
fn failed_runs_retry_with_backoff() {
    let setup = Setup::new();
    let world = &setup.world;
    let mut core = setup.core();
    core.tick();
    world.started();
    finish(
        &mut core,
        1,
        Err(Failure {
            message: "can't back up plan `hourly` to `nas`".into(),
            causes: vec!["the disk isn't plugged in".into()],
        }),
    );
    let status = status(&mut core);
    let hourly = plan_view(&status, "hourly");
    assert_eq!(hourly.failures, 1);
    assert_eq!(hourly.next, Next::At(UnixTime::from_secs(T0 + 15 * 60)));
    assert_eq!(
        hourly.last_error.as_ref().unwrap().causes,
        ["the disk isn't plugged in"]
    );
    world.set_time(T0 + 15 * 60);
    core.tick();
    assert_eq!(world.started(), [(3, "run hourly".into())]);
}

#[test]
fn a_plan_waits_while_its_condition_is_not_met() {
    let setup = Setup::new();
    let world = &setup.world;
    world.set_ac_power(Some(false));
    let mut core = setup.core();
    core.tick();
    // The hourly plan has no conditions and runs; the nightly one waits for
    // AC power, without blocking anything.
    assert_eq!(world.started(), [(1, "run hourly".into())]);
    let photos = answer(
        &mut core,
        Request::Enqueue {
            job: run("photos"),
            priority: None,
            wait: false,
        },
    );
    assert!(matches!(
        photos,
        Response::Queued {
            already_waiting: false,
            ..
        }
    ));
    assert_eq!(world.started(), [(3, "run photos".into())]);

    let waiting = queue(&mut core).waiting;
    assert_eq!(names(&waiting), ["nightly"]);
    assert_eq!(
        waiting[0].blocked,
        Some(Blocked::Unmet {
            unmet: Unmet::AcPower { wanted: true }
        })
    );
    assert_eq!(
        plan_view(&status(&mut core), "nightly")
            .job
            .as_ref()
            .unwrap()
            .state,
        JobState::Waiting
    );

    world.set_ac_power(Some(true));
    finish(&mut core, 3, Ok(summary("photos")));
    assert_eq!(world.started(), [(2, "run nightly".into())]);
}

#[test]
fn the_queue_reorders_cancels_and_pauses() {
    let setup = Setup::new();
    let world = &setup.world;
    let mut core = setup.core();
    answer(&mut core, Request::Pause);
    for name in ["photos", "music", "urgent"] {
        answer(
            &mut core,
            Request::Enqueue {
                job: run(name),
                priority: None,
                wait: false,
            },
        );
    }
    // A run that's already waiting isn't queued twice.
    let again = answer(
        &mut core,
        Request::Enqueue {
            job: run("photos"),
            priority: Some(JobPriority::Urgent),
            wait: false,
        },
    );
    let Response::Queued {
        job,
        already_waiting: true,
    } = again
    else {
        panic!("{again:?}");
    };
    assert_eq!(job.id, JobId::new(1));

    core.tick();
    assert!(world.started().is_empty(), "the queue is paused");
    let queue_now = queue(&mut core);
    assert!(queue_now.paused);
    // The schedule's runs join; the urgent plan runs first.
    assert_eq!(
        names(&queue_now.waiting),
        ["urgent", "photos", "music", "hourly", "nightly"]
    );
    assert_eq!(queue_now.waiting[1].position, Some(1));
    assert_eq!(queue_now.waiting[0].blocked, Some(Blocked::Paused));

    let id = |name: &str| {
        queue_now
            .waiting
            .iter()
            .find(|j| j.kind == run(name))
            .unwrap()
            .id
    };
    let (photos, music, nightly) = (id("photos"), id("music"), id("nightly"));
    answer(
        &mut core,
        Request::Move {
            job: music,
            to: Move::Next,
        },
    );
    answer(
        &mut core,
        Request::Prioritize {
            job: nightly,
            priority: JobPriority::Urgent,
        },
    );
    let Response::Queue(after) = answer(&mut core, Request::Cancel { job: photos }) else {
        panic!();
    };
    assert_eq!(
        names(&after.waiting),
        ["urgent", "nightly", "music", "hourly"]
    );
    assert_eq!(after.waiting[1].queued_as, JobPriority::Normal);
    assert_eq!(after.finished[0].id, photos);
    assert_eq!(after.finished[0].state, JobState::Cancelled);
    assert!(matches!(
        ask(
            &mut core,
            Request::Move {
                job: JobId::new(99),
                to: Move::Up
            }
        )
        .pop(),
        Some(Reply::Error(_))
    ));

    // Resumed, jobs start in the new order: one per destination, at most
    // two at once.
    answer(&mut core, Request::Resume);
    assert_eq!(
        world.started(),
        [(3, "run urgent".into()), (4, "run hourly".into())]
    );
    finish(&mut core, 3, Ok(summary("urgent")));
    assert_eq!(world.started(), [(5, "run nightly".into())]);

    // Cancelling a running job stops it, and it ends cancelled.
    answer(&mut core, Request::Cancel { job: JobId::new(5) });
    assert_eq!(*world.cancelled.lock().unwrap(), [JobId::new(5)]);
    assert!(
        queue(&mut core)
            .running
            .iter()
            .any(|j| j.id == JobId::new(5) && j.cancelling)
    );
    finish(&mut core, 5, Err(Failure::new("cancelled")));
    let queue_now = queue(&mut core);
    assert_eq!(queue_now.finished[0].state, JobState::Cancelled);
    assert_eq!(world.started(), [(2, "run music".into())]);

    // A finished job can be retried.
    let Response::Queued { job, .. } = answer(&mut core, Request::Retry { job: photos }) else {
        panic!();
    };
    assert_eq!(job.kind, run("photos"));
}

#[test]
fn a_killed_daemon_resumes_its_queue() {
    let setup = Setup::new();
    let world = &setup.world;
    {
        let mut core = setup.core();
        answer(&mut core, Request::Pause);
        core.tick();
        for name in ["photos", "music"] {
            answer(
                &mut core,
                Request::Enqueue {
                    job: run(name),
                    priority: None,
                    wait: false,
                },
            );
        }
        answer(
            &mut core,
            Request::Move {
                job: JobId::new(4),
                to: Move::Next,
            },
        );
        answer(&mut core, Request::Resume);
        assert_eq!(
            world.started(),
            [(4, "run music".into()), (1, "run hourly".into())]
        );
        // The process dies with two jobs running and two waiting.
    }
    let mut core = setup.core();
    let queue_now = queue(&mut core);
    assert!(queue_now.running.is_empty());
    assert_eq!(
        names(&queue_now.waiting),
        ["hourly", "music", "nightly", "photos"]
    );
    assert!(queue_now.waiting[0].interrupted);
    core.tick();
    assert_eq!(
        world.started(),
        [(1, "run hourly".into()), (4, "run music".into())]
    );
}

#[test]
fn waiting_clients_follow_their_job() {
    let setup = Setup::new();
    let world = &setup.world;
    let mut core = setup.core();
    answer(&mut core, Request::Pause);
    let (reply, mut replies) = mpsc::unbounded_channel();
    core.handle(CoreMsg::Request {
        request: Request::Enqueue {
            job: run("photos"),
            priority: None,
            wait: true,
        },
        reply,
    });
    answer(&mut core, Request::Resume);
    assert_eq!(world.started(), [(1, "run photos".into())]);
    core.handle(CoreMsg::Progress {
        job: JobId::new(1),
        progress: sietch_proto::ProgressView {
            files_read: 3,
            bytes_read: ByteSize::from_bytes(10),
            current: "/home/u/a".into(),
        },
    });
    finish(&mut core, 1, Ok(summary("photos")));
    let mut seen = Vec::new();
    while let Ok(reply) = replies.try_recv() {
        seen.push(match reply {
            Reply::Event(Event::Queued { .. }) => "queued".to_owned(),
            Reply::Event(Event::Started { .. }) => "started".to_owned(),
            Reply::Event(Event::Progress { progress, .. }) => {
                format!("progress {}", progress.files_read)
            }
            Reply::Done(response) => match *response {
                Response::Finished { job } => format!("finished {}", job.state),
                other => format!("{other:?}"),
            },
            Reply::Error(failure) => failure.message,
        });
    }
    assert_eq!(
        seen,
        ["queued", "started", "progress 3", "finished succeeded"]
    );
    // Asking again for a job that has ended answers at once.
    let Response::Finished { job } = answer(&mut core, Request::Wait { job: JobId::new(1) }) else {
        panic!();
    };
    assert!(matches!(job.result, Some(JobResult::Run(_))));
}

#[test]
fn jobs_asked_for_are_checked() {
    let setup = Setup::new();
    let mut core = setup.core();
    let refused = |core: &mut Core<FakeHost, FakeRunner>, job| match ask(
        core,
        Request::Enqueue {
            job,
            priority: None,
            wait: false,
        },
    )
    .pop()
    {
        Some(Reply::Error(failure)) => failure.message,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        refused(&mut core, run("nope")),
        "there is no plan `nope`; plans: hourly, music, nightly, photos, urgent"
    );
    assert!(
        refused(
            &mut core,
            JobKind::Cleanup {
                plan: plan("photos"),
                dry_run: true
            }
        )
        .starts_with("plan `photos` has no retention")
    );
    let restore = |to: &str| JobKind::Restore {
        snapshot: "latest".into(),
        device: None,
        plan: None,
        destination: None,
        paths: vec![],
        to: to.into(),
        overwrite: false,
        flat: false,
    };
    assert_eq!(
        refused(&mut core, restore("/tmp/x")),
        "say which destination to restore from, with --dest or --plan"
    );
    let Response::Queued { job, .. } = answer(
        &mut core,
        Request::Enqueue {
            job: JobKind::Restore {
                snapshot: "latest".into(),
                device: None,
                plan: Some(plan("photos")),
                destination: None,
                paths: vec![],
                to: "/tmp/x".into(),
                overwrite: false,
                flat: false,
            },
            priority: None,
            wait: false,
        },
    ) else {
        panic!();
    };
    assert_eq!(job.priority, JobPriority::Urgent);
    let JobKind::Restore { destination, .. } = job.kind else {
        panic!();
    };
    assert_eq!(destination.unwrap().as_str(), "usb");
}

#[test]
fn a_broken_config_keeps_the_last_good_one() {
    let setup = Setup::new();
    let mut core = setup.core();
    std::fs::write(
        setup.paths.config_dir.join("sietch.toml"),
        "[plan.x]\nschedule = \"often\"\n",
    )
    .unwrap();
    let status = status(&mut core);
    assert_eq!(status.plans.len(), 5);
    assert_eq!(
        status.config_problem.unwrap().message,
        "the config has problems"
    );
}
