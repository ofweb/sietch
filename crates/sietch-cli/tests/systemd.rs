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
fn bare_sietch_prints_help_without_side_effects() {
    let sandbox = Sandbox::new("bare");
    let out = sandbox.sietch(&[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    assert!(stdout.contains("Usage: sietch"), "{stdout}");
    assert!(!sandbox.0.join("xdg/systemd/user").exists());
    assert!(!sandbox.0.join("home/.local/share/applications").exists());
}

#[test]
fn installed_units_are_valid() {
    if !have("systemd-analyze") {
        return;
    }
    let sandbox = Sandbox::new("install");
    let out = Command::new(env!("CARGO_BIN_EXE_sietch"))
        .args(["daemon", "install", "--no-start"])
        .envs(sandbox.vars())
        .env("XDG_DATA_HOME", sandbox.0.join("xdg-data"))
        .output()
        .unwrap();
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
    let desktop =
        fs::read_to_string(sandbox.0.join("xdg-data/applications/sietch.desktop")).unwrap();
    assert!(
        desktop.contains(&format!("Exec={} ui --yes", env!("CARGO_BIN_EXE_sietch"))),
        "{desktop}"
    );
    let icon = fs::read_to_string(
        sandbox
            .0
            .join("xdg-data/icons/hicolor/scalable/apps/sietch.svg"),
    )
    .unwrap();
    assert!(icon.contains("<svg"), "{icon}");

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

fn write_fake_bin(dir: &Path, name: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn daemon_install_and_lifecycle_run_systemctl_and_journalctl() {
    let sandbox = Sandbox::new("lifecycle");
    let fake_bin = sandbox.0.join("bin");
    let log = sandbox.0.join("cmd.log");
    write_fake_bin(
        &fake_bin,
        "systemctl",
        &format!(
            "echo \"systemctl $*\" >> \"{}\"\n\
             echo \"fake-systemctl-ok $*\"",
            log.display()
        ),
    );
    write_fake_bin(
        &fake_bin,
        "journalctl",
        &format!(
            "echo \"journalctl $*\" >> \"{}\"\n\
             echo \"Dec 11 sietch daemon listening\"",
            log.display()
        ),
    );
    write_fake_bin(
        &fake_bin,
        "loginctl",
        &format!("echo \"loginctl $*\" >> \"{}\"\nexit 1", log.display()),
    );
    let path_env = format!(
        "{}:{}",
        fake_bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_sietch"))
            .args(args)
            .envs(sandbox.vars())
            .env("XDG_DATA_HOME", sandbox.0.join("xdg-data"))
            .env("PATH", &path_env)
            .output()
            .unwrap()
    };

    let out = run(&["daemon", "install"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    assert!(
        stdout.contains("$ systemctl --user daemon-reload"),
        "{stdout}"
    );
    assert!(
        stdout.contains("$ systemctl --user enable --now sietch.socket sietch.service"),
        "{stdout}"
    );
    assert!(
        stdout.contains("fake-systemctl-ok --user daemon-reload"),
        "{stdout}"
    );

    for args in [
        &["daemon", "start"][..],
        &["daemon", "stop"][..],
        &["daemon", "restart"][..],
        &["daemon", "status"][..],
        &["daemon", "logs", "-n", "10"][..],
    ] {
        let out = run(args);
        assert!(out.status.success(), "{args:?}: {}", text(&out.stderr));
    }

    let recorded = fs::read_to_string(&log).unwrap();
    assert!(
        recorded.contains("systemctl --user daemon-reload"),
        "{recorded}"
    );
    assert!(
        recorded.contains("systemctl --user enable --now sietch.socket sietch.service"),
        "{recorded}"
    );
    assert!(
        recorded.contains("journalctl --user -u sietch.service -n 10 --no-pager"),
        "{recorded}"
    );
    assert!(
        !recorded.contains("enable-linger"),
        "install must never change linger: {recorded}"
    );
}

#[test]
fn ui_bootstrap_respects_custom_paths_failed_state_mismatch_and_notifications() {
    let sandbox = Sandbox::new("ui-bootstrap");
    let fake_bin = sandbox.0.join("bin");

    // 1. Custom paths (SIETCH_CONFIG_DIR / SIETCH_HOME): never touch systemd or desktop.
    let out = sandbox.sietch(&["ui", "--yes", "--no-browser"]);
    assert!(!out.status.success());
    let stderr = text(&out.stderr);
    assert!(stderr.contains("no daemon answers"), "{stderr}");
    assert!(!sandbox.0.join("xdg/systemd/user").exists());

    // Helper for standard-path (non-custom) isolated run using only XDG + HOME.
    let notify_log = sandbox.0.join("notify.log");
    let run_std = |args: &[&str], path_prefix: &Path| {
        let path_env = format!(
            "{}:{}",
            path_prefix.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        Command::new(env!("CARGO_BIN_EXE_sietch"))
            .args(args)
            .env_remove("SIETCH_CONFIG_DIR")
            .env_remove("SIETCH_HOME")
            .env_remove("SIETCH_UI_LISTEN")
            .env("HOME", sandbox.0.join("home"))
            .env("XDG_CONFIG_HOME", sandbox.0.join("xdg"))
            .env("XDG_DATA_HOME", sandbox.0.join("xdg-data"))
            .env("XDG_RUNTIME_DIR", sandbox.0.join("run"))
            .env("SIETCH_NOTIFY_LOG", &notify_log)
            .env("PATH", path_env)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };

    // 2. Non-systemd host: reports systemctl error and `sietch daemon run`.
    let non_systemd_bin = sandbox.0.join("bin-nonsystemd");
    write_fake_bin(
        &non_systemd_bin,
        "systemctl",
        "echo 'System has not been booted with systemd as init system' >&2\nexit 1",
    );
    let out = run_std(&["ui", "--no-browser"], &non_systemd_bin);
    assert!(!out.status.success());
    let stderr = text(&out.stderr);
    assert!(stderr.contains("sietch daemon run"), "{stderr}");
    assert!(stderr.contains("not been booted with systemd"), "{stderr}");
    let notes = fs::read_to_string(&notify_log).unwrap();
    assert!(
        notes.contains("sietch doctor") && notes.contains("sietch daemon logs"),
        "{notes}"
    );

    // 3. Systemd available, no units yet, non-interactive without --yes: prints exact commands, never writes units.
    write_fake_bin(
        &fake_bin,
        "systemctl",
        "if [ \"$2\" = \"is-active\" ]; then echo inactive; exit 3; fi\nexit 0",
    );
    let out = run_std(&["ui", "--no-browser"], &fake_bin);
    assert!(!out.status.success());
    let stderr = text(&out.stderr);
    assert!(stderr.contains("sietch daemon install"), "{stderr}");
    assert!(!sandbox.0.join("xdg/systemd/user/sietch.service").exists());

    // 4. Units exist with failed state: never overwrites unit, prints journal tail.
    let unit_dir = sandbox.0.join("xdg/systemd/user");
    fs::create_dir_all(&unit_dir).unwrap();
    let original_service = "[Service]\nExecStart=/custom/old/sietch daemon run\n";
    fs::write(unit_dir.join("sietch.service"), original_service).unwrap();
    fs::write(unit_dir.join("sietch.socket"), "[Socket]\n").unwrap();
    let failed_bin = sandbox.0.join("bin-failed");
    write_fake_bin(
        &failed_bin,
        "systemctl",
        "if [ \"$2\" = \"is-active\" ] && [ \"$3\" = \"sietch.service\" ]; then echo failed; exit 3; fi\n\
         if [ \"$2\" = \"is-active\" ]; then echo inactive; exit 3; fi\n\
         if [ \"$2\" = \"status\" ]; then echo 'Active: failed (Result: exit-code)'; exit 3; fi\n\
         exit 0",
    );
    write_fake_bin(
        &failed_bin,
        "journalctl",
        "echo 'ERROR: fake daemon crash line'",
    );
    let out = run_std(&["ui", "--no-browser"], &failed_bin);
    assert!(!out.status.success());
    let stderr = text(&out.stderr);
    assert!(stderr.contains("fake daemon crash line"), "{stderr}");
    assert!(stderr.contains("failed"), "{stderr}");
    assert_eq!(
        fs::read_to_string(unit_dir.join("sietch.service")).unwrap(),
        original_service,
        "failed service unit must not be overwritten"
    );

    // 5. Units exist, stopped, ExecStart mismatch: reports mismatch.
    let out = run_std(&["ui", "--no-browser"], &fake_bin);
    assert!(!out.status.success());
    let stderr = text(&out.stderr);
    assert!(stderr.contains("/custom/old/sietch"), "{stderr}");
    assert!(stderr.contains("different binary"), "{stderr}");
}

#[test]
fn doctor_reports_text_json_and_markdown_offline() {
    let sandbox = Sandbox::new("doctor");
    let out = sandbox.sietch(&["doctor", "--json"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["daemon"]["status"], "unreachable");
    assert_eq!(json["config"]["status"], "valid");
    assert_eq!(json["config"]["destinations"], 1);
    let md_field = json["markdown"].as_str().unwrap();
    assert!(md_field.contains("## Sietch Diagnostics"));
    let home_str = sandbox.0.join("home").to_string_lossy().into_owned();
    assert!(
        !md_field.contains(&home_str),
        "$HOME must be redacted to `~`: {md_field}"
    );

    let md = sandbox.sietch(&["doctor", "--markdown"]);
    assert!(md.status.success(), "{}", text(&md.stderr));
    let md_text = text(&md.stdout);
    assert!(md_text.contains("### Linux service & desktop"), "{md_text}");
    assert!(md_text.contains("### Credential store"), "{md_text}");

    let plain = sandbox.sietch(&["doctor"]);
    assert!(plain.status.success(), "{}", text(&plain.stderr));
    let plain_text = text(&plain.stdout);
    assert!(plain_text.contains("Sietch diagnostics"), "{plain_text}");
    assert!(plain_text.contains("Linger:"), "{plain_text}");

    // Empty conf.d/ without sietch.toml reports unconfigured (not invalid).
    let empty_cfg = Sandbox::new("doctor-empty-confd");
    let _ = fs::remove_file(empty_cfg.0.join("config/sietch.toml"));
    fs::create_dir_all(empty_cfg.0.join("config/conf.d")).unwrap();
    let out_empty = empty_cfg.sietch(&["doctor", "--json"]);
    assert!(out_empty.status.success(), "{}", text(&out_empty.stderr));
    let json_empty: serde_json::Value = serde_json::from_slice(&out_empty.stdout).unwrap();
    assert_eq!(json_empty["config"]["status"], "unconfigured");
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
