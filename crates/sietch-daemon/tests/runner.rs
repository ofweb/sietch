//! `ProcessRunner` against stand-in workers: shell scripts that answer the
//! way a `sietch worker` would, or crash.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use sietch_daemon::{CoreMsg, Paths, ProcessRunner, Runner, WorkOrder};
use sietch_proto::{Failure, JobResult};
use sietch_sched::{Job, JobKind};
use sietch_secrets::{Env, Resolver};
use sietch_types::{DestinationId, DeviceId, JobId, JobPriority, PlanId, SecretRef, UnixTime};
use tokio::sync::mpsc;

fn worker(dir: &Path, script: &str) -> ProcessRunner {
    let exe = dir.join("worker.sh");
    std::fs::write(&exe, format!("#!/bin/sh\n{script}")).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let secrets = Resolver::new(Env::process().set("SIETCH_TEST_RUNNER_PW", "pw"));
    let paths = Paths {
        config_dir: dir.to_owned(),
        home: "/home/u".to_owned(),
        data_dir: dir.to_owned(),
        socket: dir.join("sietch.sock"),
        setup: sietch_daemon::PathSetup::Custom,
    };
    ProcessRunner::new(exe, paths, Arc::new(secrets))
}

fn order(id: u64) -> WorkOrder {
    WorkOrder {
        job: Job::new(
            JobId::new(id),
            JobKind::Run {
                plan: PlanId::new("docs").unwrap(),
            },
            JobPriority::Normal,
        ),
        device: DeviceId::new("laptop").unwrap(),
        destination: DestinationId::new("nas").unwrap(),
        password: Some(SecretRef::new("env://SIETCH_TEST_RUNNER_PW").unwrap()),
        storage_secrets: Vec::new(),
        now: UnixTime::from_secs(0),
    }
}

/// Runs one job and collects what the runner reports, up to the end.
async fn run(
    runner: &mut ProcessRunner,
    id: u64,
    cancel_after_progress: bool,
) -> (usize, Result<JobResult, Failure>) {
    let (to_core, mut messages) = mpsc::unbounded_channel();
    runner.start(order(id), to_core);
    let mut progress = 0;
    loop {
        let message = tokio::time::timeout(Duration::from_secs(20), messages.recv())
            .await
            .expect("the runner reports in time")
            .expect("the runner reports the end");
        match message {
            CoreMsg::Progress { job, .. } => {
                assert_eq!(job, JobId::new(id));
                progress += 1;
                if cancel_after_progress {
                    runner.cancel(job);
                }
            }
            CoreMsg::Finished { job, result } => {
                assert_eq!(job, JobId::new(id));
                return (progress, result);
            }
            CoreMsg::Request { .. } | CoreMsg::Records(_) | CoreMsg::Download { .. } => {
                panic!("the runner only reports on its jobs")
            }
        }
    }
}

const PROGRESS: &str =
    r#"echo '{"progress":{"files_read":1,"bytes_read":10,"current":"/home/u/a"}}'"#;

#[tokio::test]
async fn a_crashed_worker_fails_its_job_with_its_last_error_line() {
    let dir = tempfile::tempdir().unwrap();
    let mut runner = worker(
        dir.path(),
        &format!(
            "read job\n{PROGRESS}\necho 'opening the repository' >&2\necho 'disk on fire' >&2\nexit 7\n"
        ),
    );
    let (progress, result) = run(&mut runner, 1, false).await;
    assert_eq!(progress, 1);
    let failure = result.unwrap_err();
    assert_eq!(failure.message, "the worker stopped before it finished");
    assert_eq!(
        failure.causes,
        ["it exited with exit status: 7", "disk on fire"]
    );
}

#[tokio::test]
async fn the_worker_gets_the_job_and_password_on_stdin() {
    let dir = tempfile::tempdir().unwrap();
    let seen = dir.path().join("input.json");
    let mut runner = worker(
        dir.path(),
        &format!(
            "read job\necho \"$job\" > '{}'\necho '{{\"failed\":{{\"message\":\"no space\"}}}}'\n",
            seen.display()
        ),
    );
    let (_, result) = run(&mut runner, 2, false).await;
    assert_eq!(result.unwrap_err().message, "no space");
    let input: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&seen).unwrap()).unwrap();
    assert_eq!(input["password"], "pw");
    assert_eq!(input["destination"], "nas");
    assert_eq!(input["job"]["plan"], "docs");
}

#[tokio::test]
async fn cancel_stops_the_worker() {
    let dir = tempfile::tempdir().unwrap();
    let mut runner = worker(
        dir.path(),
        &format!("read job\n{PROGRESS}\nexec sleep 600\n"),
    );
    let started = std::time::Instant::now();
    let (progress, result) = run(&mut runner, 3, true).await;
    assert_eq!(progress, 1);
    assert_eq!(result.unwrap_err().message, "cancelled");
    assert!(started.elapsed() < Duration::from_secs(10));
}
