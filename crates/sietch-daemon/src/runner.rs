//! Starting and stopping the jobs the core takes from the queue.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;

use sietch_proto::Failure;
use sietch_sched::Job;
use sietch_secrets::Resolver;
use sietch_types::{DestinationId, DeviceId, JobId, SecretRef, UnixTime};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::oneshot;

use crate::Paths;
use crate::core::{CoreMsg, CoreSender};
use crate::work::{WorkerInput, WorkerOutput};

/// A job to start, with what it needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkOrder {
    pub job: Job,
    /// Who the job's runs are recorded as.
    pub device: DeviceId,
    pub destination: DestinationId,
    /// The config's password reference; without one, the worker derives
    /// the password from the device key.
    pub password: Option<SecretRef>,
    /// The secrets reaching the destination takes, such as a Drive sign-in.
    pub storage_secrets: Vec<SecretRef>,
    pub now: UnixTime,
}

/// Runs jobs off the core. When a job ends, the runner sends
/// [`CoreMsg::Finished`]; while it runs, [`CoreMsg::Progress`].
pub trait Runner: Send + 'static {
    fn start(&mut self, order: WorkOrder, to_core: CoreSender);
    /// Stops a job; it still ends with [`CoreMsg::Finished`].
    fn cancel(&mut self, job: JobId);
}

/// Runs each job in a `sietch worker` process.
pub struct ProcessRunner {
    exe: PathBuf,
    paths: Paths,
    secrets: Arc<Resolver>,
    stops: HashMap<JobId, oneshot::Sender<()>>,
}

impl ProcessRunner {
    pub fn new(exe: PathBuf, paths: Paths, secrets: Arc<Resolver>) -> Self {
        Self {
            exe,
            paths,
            secrets,
            stops: HashMap::new(),
        }
    }
}

impl Runner for ProcessRunner {
    fn start(&mut self, order: WorkOrder, to_core: CoreSender) {
        self.stops.retain(|_, stop| !stop.is_closed());
        let (stop, stopped) = oneshot::channel();
        self.stops.insert(order.job.id, stop);
        let job = order.job.id;
        let worker = Worker {
            exe: self.exe.clone(),
            paths: self.paths.clone(),
            secrets: Arc::clone(&self.secrets),
        };
        tokio::spawn(async move {
            let result = worker.run(order, &to_core, stopped).await;
            let _ = to_core.send(CoreMsg::Finished { job, result });
        });
    }

    fn cancel(&mut self, job: JobId) {
        if let Some(stop) = self.stops.remove(&job) {
            let _ = stop.send(());
        }
    }
}

struct Worker {
    exe: PathBuf,
    paths: Paths,
    secrets: Arc<Resolver>,
}

impl Worker {
    async fn run(
        self,
        order: WorkOrder,
        to_core: &CoreSender,
        mut stopped: oneshot::Receiver<()>,
    ) -> Result<sietch_proto::JobResult, Failure> {
        let id = order.job.id;
        // A password manager can take a while to answer; the core doesn't
        // wait for it.
        let wanted: Vec<SecretRef> = order
            .password
            .iter()
            .chain(&order.storage_secrets)
            .cloned()
            .collect();
        let secrets = Arc::clone(&self.secrets);
        let mut resolved = tokio::task::spawn_blocking(move || {
            wanted
                .into_iter()
                .map(|reference| {
                    let secret = secrets.resolve(&reference)?;
                    Ok((reference.to_string(), secret))
                })
                .collect::<Result<BTreeMap<_, _>, sietch_secrets::SecretError>>()
        })
        .await
        .map_err(|err| Failure::new(format!("can't read the password: {err}")))?
        .map_err(|err| {
            crate::failure(
                format!("can't open destination `{}`", order.destination),
                &err,
            )
        })?;
        let password = order
            .password
            .as_ref()
            .and_then(|reference| resolved.get(reference.as_str()).cloned());
        let storage_secrets = order
            .storage_secrets
            .iter()
            .filter_map(|reference| {
                resolved
                    .remove(reference.as_str())
                    .map(|secret| (reference.to_string(), secret.expose_secret().to_owned()))
            })
            .collect();
        let input = WorkerInput {
            job: order.job.kind.clone(),
            device: order.device.clone(),
            destination: order.destination.clone(),
            password: password.map(|password| password.expose_secret().to_owned()),
            storage_secrets,
            now: order.now,
            config_dir: self.paths.config_dir,
            home: self.paths.home,
            data_dir: self.paths.data_dir,
        };
        let mut line = serde_json::to_string(&input)
            .map_err(|err| Failure::new(format!("can't start the worker: {err}")))?;
        drop(input);
        line.push('\n');

        let mut child = tokio::process::Command::new(&self.exe)
            .arg("worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|err| crate::failure("can't start a worker process", &err))?;
        let mut stdin = child.stdin.take().expect("stdin is piped");
        let stdout = child.stdout.take().expect("stdout is piped");
        let stderr = child.stderr.take().expect("stderr is piped");
        stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|err| crate::failure("can't hand the job to its worker", &err))?;
        drop(line);

        let last_error = tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            let mut last = None;
            while let Ok(Some(line)) = lines.next_line().await {
                eprintln!("job {id}: {line}");
                last = Some(line);
            }
            last
        });

        let mut lines = BufReader::new(stdout).lines();
        let mut result = None;
        loop {
            tokio::select! {
                line = lines.next_line() => match line {
                    Ok(Some(line)) => match serde_json::from_str::<WorkerOutput>(&line) {
                        Ok(WorkerOutput::Progress(progress)) => {
                            let _ = to_core.send(CoreMsg::Progress { job: id, progress });
                        }
                        Ok(WorkerOutput::Done(done)) => result = Some(Ok(*done)),
                        Ok(WorkerOutput::Failed(failure)) => result = Some(Err(failure)),
                        Err(_) => eprintln!("job {id}: {line}"),
                    },
                    Ok(None) | Err(_) => break,
                },
                _ = &mut stopped => {
                    let _ = child.kill().await;
                    return Err(Failure::new("cancelled"));
                }
            }
        }
        drop(stdin);
        let status = child.wait().await;
        let last = last_error.await.ok().flatten();
        result.unwrap_or_else(|| {
            let mut failure = Failure::new("the worker stopped before it finished");
            if let Ok(status) = status {
                failure.causes.push(format!("it exited with {status}"));
            }
            failure.causes.extend(last);
            Err(failure)
        })
    }
}
