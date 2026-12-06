//! The daemon under systemd: the units `sietch daemon install` writes are
//! valid, and the daemon serves on the socket systemd hands it.
//!
//! These need systemd's tools. They skip without them, unless
//! `SIETCH_REQUIRE_SYSTEMD` is set, as it is in CI.
#![cfg(target_os = "linux")]

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

struct Sandbox(PathBuf);

impl Sandbox {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("sietch-systemd-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(
            root.join("config/sietch.toml"),
            "[destination.d]\nplugin = \"local\"\npath = \"/backups\"\npassword = \"env://PW\"\n",
        )
        .unwrap();
        Self(root)
    }

    fn vars(&self) -> [(&'static str, PathBuf); 5] {
        [
            ("HOME", self.0.join("home")),
            ("SIETCH_CONFIG_DIR", self.0.join("config")),
            ("SIETCH_HOME", self.0.join("data")),
            ("XDG_RUNTIME_DIR", self.0.join("run")),
            ("XDG_CONFIG_HOME", self.0.join("xdg")),
        ]
    }

    fn sietch(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_sietch"))
            .args(args)
            .envs(self.vars())
            .output()
            .unwrap()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Whether `tool` can run here; without it the test skips, unless systemd is
/// required.
fn have(tool: &str) -> bool {
    match Command::new(tool).arg("--version").output() {
        Ok(out) if out.status.success() => true,
        _ if std::env::var_os("SIETCH_REQUIRE_SYSTEMD").is_none() => {
            eprintln!("skipping: {tool} isn't available");
            false
        }
        _ => panic!("{tool} is required here"),
    }
}

#[test]
fn installed_units_are_valid() {
    if !have("systemd-analyze") {
        return;
    }
    let sandbox = Sandbox::new("install");
    let out = sandbox.sietch(&["daemon", "install"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let dir = sandbox.0.join("xdg/systemd/user");
    let service = fs::read_to_string(dir.join("sietch.service")).unwrap();
    assert!(
        service.contains(&format!(
            "ExecStart={} daemon run",
            env!("CARGO_BIN_EXE_sietch")
        )),
        "{service}"
    );
    // verify warns about unknown keys and bad values but still exits 0, so
    // any line about our units is a problem. It also checks the units they
    // pull in, and those are the machine's business.
    let out = Command::new("systemd-analyze")
        .arg("verify")
        .arg(dir.join("sietch.socket"))
        .arg(dir.join("sietch.service"))
        .output()
        .unwrap();
    let output = format!("{}{}", text(&out.stdout), text(&out.stderr));
    let ours: Vec<&str> = output
        .lines()
        .filter(|line| line.contains("sietch"))
        .collect();
    assert!(out.status.success() && ours.is_empty(), "{output}");
}

fn wait_for(path: &Path) {
    let started = Instant::now();
    while !path.exists() {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{} never appeared",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// As `sietch.socket` does: systemd listens, and starts the daemon with the
/// socket on the first connection.
#[test]
fn the_daemon_serves_on_the_socket_systemd_passes_in() {
    if !have("systemd-socket-activate") {
        return;
    }
    let sandbox = Sandbox::new("activate");
    let socket = sandbox.0.join("run/sietch/sietch.sock");
    fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let mut activate = Command::new("systemd-socket-activate");
    activate.arg("--listen").arg(&socket);
    // It passes on only the environment it's told to.
    for (name, value) in sandbox.vars() {
        activate
            .arg("--setenv")
            .arg(format!("{name}={}", value.display()));
    }
    let mut daemon = activate
        .args([env!("CARGO_BIN_EXE_sietch"), "daemon", "run"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    wait_for(&socket);

    let out = sandbox.sietch(&["dest", "ls", "--json"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let destinations: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(destinations[0]["name"], "d");
    let out = sandbox.sietch(&["status"]);
    assert!(out.status.success(), "{}", text(&out.stderr));

    // The activator execs the daemon, so it has the same process id; systemd
    // stops a service with SIGTERM.
    let term = Command::new("kill")
        .args(["-TERM", &daemon.id().to_string()])
        .status()
        .unwrap();
    assert!(term.success());
    let status = daemon.wait().unwrap();
    let mut log = String::new();
    daemon
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut log)
        .unwrap();
    assert!(status.success(), "{status}: {log}");
    assert!(
        log.contains("sietch daemon listening on the socket systemd passed in"),
        "{log}"
    );
    // The socket is systemd's: it stays for the next start.
    assert!(socket.exists());
}
