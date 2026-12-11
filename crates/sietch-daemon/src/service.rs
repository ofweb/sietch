//! `sietch daemon`: starting, serving and stopping.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sietch_proto::Failure;
use sietch_secrets::{Env, Resolver};
use sietch_store::Store;
use tokio::net::{TcpListener, UnixListener};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc;
use tokio::time::MissedTickBehavior;

use crate::core::Core;
use crate::host::{Host, SystemHost, TestHost};
use crate::runner::ProcessRunner;
use crate::web::{self, UiAuth};
use crate::{Paths, server};

/// How many jobs run at once, on different destinations.
const LIMIT: usize = 2;

/// Runs the daemon until it's told to stop.
pub fn run(paths: Paths) -> Result<(), Failure> {
    tokio::runtime::Runtime::new()
        .map_err(|err| crate::failure("can't start the daemon", &err))?
        .block_on(serve(paths))
}

fn io_failure(message: String) -> impl FnOnce(std::io::Error) -> Failure {
    move |err| crate::failure(message, &err)
}

/// The socket systemd handed over, or one of our own.
fn listener(paths: &Paths) -> Result<(UnixListener, bool), Failure> {
    let failed = || format!("can't listen on {}", paths.socket.display());
    if let Some(socket) = sietch_os::activation_socket().map_err(io_failure(failed()))? {
        socket.set_nonblocking(true).map_err(io_failure(failed()))?;
        return Ok((
            UnixListener::from_std(socket).map_err(io_failure(failed()))?,
            false,
        ));
    }
    if let Some(dir) = paths.socket.parent() {
        fs::create_dir_all(dir).map_err(io_failure(failed()))?;
        // Only this user may talk to the daemon.
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .map_err(io_failure(failed()))?;
    }
    // The lock is held, so a socket file left behind is from a daemon that
    // died.
    let _ = fs::remove_file(&paths.socket);
    Ok((
        UnixListener::bind(&paths.socket).map_err(io_failure(failed()))?,
        true,
    ))
}

async fn serve(paths: Paths) -> Result<(), Failure> {
    fs::create_dir_all(&paths.data_dir).map_err(io_failure(format!(
        "can't create {}",
        paths.data_dir.display()
    )))?;
    let lock_path = paths.data_dir.join("daemon.lock");
    let lock = fs::File::create(&lock_path)
        .map_err(io_failure(format!("can't create {}", lock_path.display())))?;
    if lock.try_lock().is_err() {
        return Err(Failure::new(format!(
            "another sietch daemon is already running for {}",
            paths.data_dir.display()
        )));
    }
    let store = Store::open(&paths.data_dir.join("local.db"))
        .map_err(|err| crate::failure("can't open the local database", &err))?;
    let (listener, bound) = listener(&paths)?;
    let listening = if bound {
        format!("listening on {}", paths.socket.display())
    } else {
        "listening on the socket systemd passed in".to_owned()
    };
    let exe = std::env::current_exe()
        .map_err(|err| crate::failure("can't find the sietch binary", &err))?;
    let secrets = Arc::new(
        Resolver::new(Env::process())
            .with_credentials_dir(crate::secrets_ops::credentials_dir(&paths)),
    );
    let runner = ProcessRunner::new(exe, paths.clone(), Arc::clone(&secrets));
    let watchdog = sietch_os::watchdog_interval();
    let result = match TestHost::from_env() {
        Some(host) => {
            main_loop(
                host,
                runner,
                store,
                &paths,
                secrets,
                (listener, &listening),
                watchdog,
            )
            .await
        }
        None => {
            let tick = watchdog.map_or(Duration::from_secs(30), |w| {
                (w / 2).min(Duration::from_secs(30))
            });
            let host = SystemHost::start(tick);
            main_loop(
                host,
                runner,
                store,
                &paths,
                secrets,
                (listener, &listening),
                watchdog,
            )
            .await
        }
    };
    sietch_os::notify_stopping();
    if bound {
        let _ = fs::remove_file(&paths.socket);
    }
    drop(lock);
    result
}

/// The port the web UI is on when nothing else has it. Another user's
/// daemon on the same computer gets a free one; `sietch ui` always knows
/// which.
const UI_PORT: u16 = 7457;

/// 127.0.0.1 only: other computers reach it through `tailscale serve`
/// (later). `SIETCH_UI_LISTEN` names another address, `127.0.0.1:0` for any
/// free port.
async fn web_listener() -> Result<TcpListener, Failure> {
    if let Some(addr) = std::env::var_os("SIETCH_UI_LISTEN") {
        let addr = addr.to_string_lossy().into_owned();
        return TcpListener::bind(&addr)
            .await
            .map_err(io_failure(format!("can't listen on {addr}")));
    }
    match TcpListener::bind(("127.0.0.1", UI_PORT)).await {
        Ok(listener) => Ok(listener),
        Err(_) => TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(io_failure("can't listen on 127.0.0.1".to_owned())),
    }
}

async fn main_loop<H: Host>(
    host: H,
    runner: ProcessRunner,
    store: Store,
    paths: &Paths,
    secrets: Arc<Resolver>,
    (listener, listening): (UnixListener, &str),
    watchdog: Option<Duration>,
) -> Result<(), Failure> {
    let (to_core, mut messages) = mpsc::unbounded_channel();
    let mut core = Core::new(
        host,
        runner,
        store,
        paths.clone(),
        secrets,
        to_core.clone(),
        LIMIT,
    )?;
    tokio::spawn(server::serve(listener, to_core.clone()));
    match web_listener().await {
        Ok(web) => {
            let addr = web
                .local_addr()
                .map_err(|err| crate::failure("can't serve the web UI", &err))?;
            let session = crate::device_key(&paths.config_dir)?.ui_session();
            let auth = Arc::new(UiAuth::new(addr, session));
            core.set_ui(Arc::clone(&auth));
            tokio::spawn(web::serve(web, auth, to_core, core.changes()));
            eprintln!("sietch web UI on http://{addr} (`sietch ui` signs a browser in)");
        }
        Err(failure) => eprintln!("no web UI: {}", failure.one_line()),
    }
    let stop_failed = |err| crate::failure("can't listen for signals", &err);
    let mut terminate = signal(SignalKind::terminate()).map_err(stop_failed)?;
    let mut interrupt = signal(SignalKind::interrupt()).map_err(stop_failed)?;
    let mut ticks = tokio::time::interval(core.tick_interval());
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    sietch_os::notify_ready();
    eprintln!("sietch daemon {listening}");
    let mut last_watchdog = Instant::now();
    loop {
        tokio::select! {
            message = messages.recv() => match message {
                Some(message) => core.handle(message),
                None => break,
            },
            _ = ticks.tick() => core.tick(),
            _ = terminate.recv() => break,
            _ = interrupt.recv() => break,
        }
        if let Some(interval) = watchdog
            && last_watchdog.elapsed() >= interval / 2
        {
            sietch_os::notify_watchdog();
            last_watchdog = Instant::now();
        }
    }
    eprintln!("sietch daemon stopping");
    Ok(())
}
