//! A `sietch daemon` for a test, stopped when the test ends.
#![allow(dead_code, reason = "each test file uses part of this")]

use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub struct Daemon {
    child: Child,
    pub socket: PathBuf,
}

impl Daemon {
    /// Starts `sietch daemon` with the environment `setup` gives it, and
    /// waits until it answers on `socket`.
    pub fn start(socket: &Path, setup: impl FnOnce(&mut Command)) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sietch"));
        command
            .arg("daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        setup(&mut command);
        let mut child = command.spawn().unwrap();
        let started = Instant::now();
        while UnixStream::connect(socket).is_err() {
            if let Ok(Some(status)) = child.try_wait() {
                panic!("the daemon exited at once: {status}");
            }
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "the daemon didn't start listening on {}",
                socket.display()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        Self {
            child,
            socket: socket.to_owned(),
        }
    }

    /// Kills the daemon as a crash or power cut would.
    pub fn kill(mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
