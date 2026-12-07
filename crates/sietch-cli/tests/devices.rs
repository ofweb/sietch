//! M5 end to end: two simulated computers pair through a shared
//! destination folder. Each keeps its own repository there, with a password
//! only it can derive, and gives the other a read key; each shows the
//! other's status, files and settings while the other's daemon is stopped,
//! and restores from the other's snapshots. A device that wasn't paired is
//! ignored, a device that stops running shows as stale, and removing a
//! device takes its read keys away.
#![cfg(unix)]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

const T: i64 = 1_767_571_200;

fn laptop_config(nas: &Path) -> String {
    format!(
        r#"[device]
id = "laptop"

[destination.nas]
plugin   = "local"
path     = "{nas}"

[plan.docs]
destination = "nas"
schedule    = "manual"

[[rule]]
name   = "documents"
match  = "glob:~/Documents/**"
action = "include"
to     = ["docs"]
"#,
        nas = nas.display()
    )
}

/// What a computer adds to its config once it has joined.
const DESK_PLANS: &str = r#"
[plan.docs]
destination = "nas"
schedule    = "daily"
retention   = { last = 1 }

[[rule]]
name   = "documents"
match  = "glob:~/Documents/**"
action = "include"
to     = ["docs"]
"#;

/// One computer: its home, config, data, clock and socket in a folder of
/// its own.
struct Device {
    root: PathBuf,
}

impl Device {
    fn new(root: PathBuf, config: &str) -> Self {
        fs::create_dir_all(root.join("config")).unwrap();
        fs::create_dir_all(root.join("home/Documents")).unwrap();
        fs::write(root.join("config/sietch.toml"), config).unwrap();
        let device = Self { root };
        device.set_clock(T);
        device
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn config_file(&self) -> PathBuf {
        self.root.join("config/sietch.toml")
    }

    fn set_clock(&self, at: i64) {
        fs::write(self.root.join("clock"), at.to_string()).unwrap();
    }

    fn environment(&self, command: &mut Command) {
        command
            .env("HOME", self.home())
            .env("SIETCH_CONFIG_DIR", self.root.join("config"))
            .env("SIETCH_HOME", self.root.join("data"))
            .env("XDG_RUNTIME_DIR", self.root.join("run"))
            .env("SIETCH_TEST_CLOCK", self.root.join("clock"));
    }

    fn daemon(&self) -> common::Daemon {
        common::Daemon::start(&self.root.join("run/sietch/sietch.sock"), |command| {
            self.environment(command);
        })
    }

    fn try_sietch(&self, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sietch"));
        self.environment(&mut command);
        command.current_dir(&self.root).args(args).output().unwrap()
    }

    fn sietch(&self, args: &[&str]) -> Output {
        let out = self.try_sietch(args);
        assert!(
            out.status.success(),
            "sietch {args:?} failed:\n{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        out
    }

    fn json(&self, args: &[&str]) -> Value {
        let mut args = args.to_vec();
        args.push("--json");
        serde_json::from_slice(&self.sietch(&args).stdout).unwrap()
    }

    /// Syncs, and returns what it says about each device in the nas.
    fn sync(&self) -> Vec<Value> {
        let out = self.try_sietch(&["sync", "--json"]);
        let synced: Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
        assert!(out.status.success(), "sync had problems: {synced:#}");
        synced[0]["devices"].as_array().unwrap().clone()
    }

    /// Syncs, expecting problems, and returns what it printed.
    fn try_sync(&self) -> String {
        let out = self.try_sietch(&["sync", "--json"]);
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    }

    /// The password of this device's own repository in the nas.
    fn password(&self) -> String {
        let out = self.sietch(&["dest", "password", "nas"]);
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn write(&self, file: &str, contents: &str) {
        let path = self.home().join("Documents").join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    fn documents(&self) -> String {
        format!("{}/Documents", self.home().display())
    }

    /// The devices this one lists, by name: through which device it trusts
    /// it, and whether stale and removed.
    fn devices(&self) -> Vec<(String, Value, bool, bool)> {
        self.json(&["devices"])["devices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| {
                (
                    d["device"].as_str().unwrap().to_owned(),
                    d["via"].clone(),
                    d["stale"].as_bool().unwrap_or(false),
                    !d["removed_at"].is_null(),
                )
            })
            .collect()
    }
}

fn about<'a>(synced: &'a [Value], device: &str) -> &'a Value {
    synced
        .iter()
        .find(|d| d["device"] == device)
        .unwrap_or_else(|| panic!("no `{device}` in {synced:#?}"))
}

fn names(listing: &Value) -> Vec<String> {
    listing
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            e["path"]
                .as_str()
                .unwrap()
                .rsplit('/')
                .next()
                .unwrap()
                .to_owned()
        })
        .collect()
}

#[test]
fn two_computers_pair() {
    let dir = tempfile::tempdir().unwrap();
    let nas = dir.path().join("nas");
    fs::create_dir_all(&nas).unwrap();
    let laptop = Device::new(dir.path().join("laptop"), &laptop_config(&nas));
    let laptop_daemon = laptop.daemon();
    laptop.sietch(&["dest", "init", "nas"]);
    laptop.write("laptop.txt", "from the laptop");
    laptop.sietch(&["run", "docs", "--wait"]);
    assert!(nas.join("laptop/config").is_file(), "its own repository");

    // The laptop invites the desk.
    assert_eq!(laptop.devices().len(), 1);
    laptop.sietch(&["invite", "desk", "--out", "invite.toml"]);
    let invite = laptop.root.join("invite.toml");
    let text = fs::read_to_string(&invite).unwrap();
    assert!(text.contains("from = \"laptop\""), "{text}");
    assert!(
        !text.contains("password"),
        "an invite holds no password: {text}"
    );
    assert_eq!(
        fs::metadata(&invite).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(laptop.json(&["devices"])["invited"][0], "desk");

    // The desk starts from nothing, joins, and makes its own repository.
    let desk = Device::new(dir.path().join("desk"), "# a new computer\n");
    let desk_daemon = desk.daemon();
    desk.sietch(&["join", invite.to_str().unwrap()]);
    let config = fs::read_to_string(desk.config_file()).unwrap();
    assert!(config.contains("id = \"desk\"") && config.contains("[destination.nas]"));
    fs::write(desk.config_file(), config + DESK_PLANS).unwrap();
    desk.sietch(&["dest", "init", "nas"]);
    assert!(nas.join("desk/config").is_file());
    desk.write("desk.txt", "from the desk");
    desk.sietch(&["run", "docs", "--wait"]);
    // It can't read the laptop's repository until the laptop gives it a key.
    let out = desk.try_sync();
    assert!(out.contains("hasn't given this device a key"), "{out}");

    // An intruder with its own repository in the nas, and no invite.
    let intruder = Device::new(
        dir.path().join("intruder"),
        &laptop_config(&nas).replace("id = \"laptop\"", "id = \"intruder\""),
    );
    let intruder_daemon = intruder.daemon();
    intruder.sietch(&["dest", "init", "nas"]);
    intruder.write("intruder.txt", "not invited");
    intruder.sietch(&["run", "docs", "--wait"]);
    let out = intruder.try_sync();
    assert!(out.contains("isn't paired"), "{out}");

    // The laptop checks the desk's join proof, pairs, and gives it a read
    // key; the intruder is ignored, and gets none.
    let synced = laptop.sync();
    assert_eq!(
        about(&synced, "desk")["problem"],
        Value::Null,
        "{synced:#?}"
    );
    assert_eq!(
        about(&synced, "intruder")["ignored"],
        "it isn't paired with this device",
        "{synced:#?}"
    );
    let readers = |owner: &str| -> Vec<String> {
        let mut readers: Vec<String> = fs::read_dir(nas.join("sietch").join(owner).join("readers"))
            .map(|entries| {
                entries
                    .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        readers.sort();
        readers
    };
    assert_eq!(readers("laptop"), ["desk"]);
    assert_eq!(readers("desk"), ["laptop"]);
    let keys = |owner: &str| fs::read_dir(nas.join(owner).join("keys")).unwrap().count();
    assert_eq!(keys("laptop"), 2, "its own and the desk's");
    let paired: Vec<_> = laptop.devices().into_iter().map(|d| d.0).collect();
    assert_eq!(paired, ["desk", "laptop"]);
    assert_eq!(
        laptop.json(&["ls", &intruder.documents(), "--device", "intruder"]),
        Value::Array(Vec::new())
    );

    // The desk reads the laptop's records now, and ignores the intruder
    // too.
    let synced = desk.sync();
    assert_eq!(
        about(&synced, "laptop")["problem"],
        Value::Null,
        "{synced:#?}"
    );
    assert!(
        about(&synced, "intruder")["ignored"].is_string(),
        "{synced:#?}"
    );
    let view = desk.json(&["devices"]);
    assert!(
        view["invited"].as_array().is_none_or(Vec::is_empty),
        "{view:#}"
    );
    drop(intruder_daemon);

    // Settings are each device's own: the laptop sees the desk's, and
    // can't change them.
    laptop.sync();
    let rules = laptop.json(&["rules", "ls", "--device", "desk"]);
    assert_eq!(rules[0]["name"], "documents", "{rules:#}");
    let shown = laptop.json(&["config", "show", "sietch.toml", "--device", "desk"]);
    assert_eq!(
        shown["files"][0]["text"],
        fs::read_to_string(desk.config_file()).unwrap().as_str()
    );
    let out = laptop.try_sietch(&["rules", "disable", "documents", "--device", "desk"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("desk"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // An edit on the desk shows on the laptop after a sync.
    desk.set_clock(T + 100);
    let edited = format!(
        "{}# the desk's edit\n",
        fs::read_to_string(desk.config_file()).unwrap()
    );
    fs::write(desk.config_file(), &edited).unwrap();
    desk.sync();
    laptop.sync();
    let shown = laptop.json(&["config", "show", "sietch.toml", "--device", "desk"]);
    assert_eq!(shown["files"][0]["text"], edited.as_str());

    // Each device cleans up its own repository, by its own retention.
    desk.write("more.txt", "a second run");
    desk.sietch(&["run", "docs", "--wait"]);
    desk.sietch(&["cleanup", "docs", "--wait"]);
    assert_eq!(desk.json(&["snapshots"]).as_array().unwrap().len(), 1);
    assert_eq!(laptop.json(&["snapshots"]).as_array().unwrap().len(), 1);
    desk.sync();
    laptop.sync();

    // Each shows the other's status and files while the other's daemon is
    // stopped, and restores from the other's snapshots.
    drop(desk_daemon);
    assert_eq!(
        names(&laptop.json(&["ls", &desk.documents(), "--device", "desk"])),
        ["desk.txt", "more.txt"]
    );
    let status = laptop.json(&["status", "--device", "desk"]);
    assert_eq!(status["device"], "desk");
    assert_eq!(status["other_device"], true);
    assert_eq!(status["plans"][0]["plan"], "docs");
    assert!(!status["plans"][0]["last_success"].is_null(), "{status:#}");
    let snapshots = laptop.json(&["snapshots", "--device", "desk"]);
    assert_eq!(snapshots.as_array().unwrap().len(), 1, "{snapshots:#}");
    let to = dir.path().join("from-the-desk");
    laptop.sietch(&[
        "restore",
        "latest",
        "--plan",
        "docs",
        "--device",
        "desk",
        "--to",
        to.to_str().unwrap(),
        "--wait",
    ]);
    let restored = to.join(desk.documents().trim_start_matches('/'));
    assert_eq!(
        fs::read_to_string(restored.join("desk.txt")).unwrap(),
        "from the desk"
    );
    assert_eq!(
        fs::read_to_string(restored.join("more.txt")).unwrap(),
        "a second run"
    );
    drop(laptop_daemon);
    let desk_daemon = desk.daemon();
    assert_eq!(
        names(&desk.json(&["ls", &laptop.documents(), "--device", "laptop"])),
        ["laptop.txt"]
    );
    let status = desk.json(&["status", "--device", "laptop"]);
    assert_eq!(status["plans"][0]["plan"], "docs");
    assert!(!status["plans"][0]["last_success"].is_null(), "{status:#}");
    drop(desk_daemon);

    // The desk stops running. Three days on, the laptop shows it stale,
    // and its daily plan overdue.
    laptop.set_clock(T + 3 * 86_400);
    let laptop_daemon = laptop.daemon();
    let devices = laptop.devices();
    assert!(devices.iter().any(|d| d.0 == "desk" && d.2), "{devices:?}");
    assert!(
        devices.iter().any(|d| d.0 == "laptop" && !d.2),
        "{devices:?}"
    );
    let status = laptop.json(&["status", "--device", "desk"]);
    assert_eq!(status["stale"], true, "{status:#}");
    assert_eq!(status["plans"][0]["stale"], true, "{status:#}");
    let text = String::from_utf8_lossy(&laptop.sietch(&["devices"]).stdout).into_owned();
    assert!(text.contains("stale"), "{text}");

    // The desk is lost. The laptop removes it: its read key goes, and what
    // the desk writes from then on doesn't count.
    let desk_daemon = desk.daemon();
    laptop.sietch(&["devices", "rm", "desk"]);
    laptop.sync();
    assert_eq!(readers("laptop"), Vec::<String>::new());
    assert_eq!(keys("laptop"), 1, "only its own");
    let out = desk.try_sync();
    assert!(out.contains("hasn't given this device a key"), "{out}");
    let out = desk.try_sietch(&["snapshots", "--device", "laptop"]);
    assert!(!out.status.success());
    desk.write("later.txt", "after the removal");
    desk.sietch(&["run", "docs", "--wait"]);
    desk.try_sync();
    let synced = laptop.sync();
    assert!(
        about(&synced, "desk")["ignored"]
            .as_str()
            .is_some_and(|ignored| ignored.contains("removed")),
        "{synced:#?}"
    );
    assert_eq!(
        names(&laptop.json(&["ls", &desk.documents(), "--device", "desk"])),
        ["desk.txt", "more.txt"]
    );
    let removed = laptop.devices();
    assert!(removed.iter().any(|d| d.0 == "desk" && d.3), "{removed:?}");

    // Plain restic reads each repository with its owner's password.
    let laptop_password = laptop.password();
    let desk_password = desk.password();
    assert_ne!(laptop_password, desk_password);
    drop(desk_daemon);
    drop(laptop_daemon);
    restic_check(&nas.join("laptop"), &laptop_password);
    restic_check(&nas.join("desk"), &desk_password);
}

/// Plain restic reads a device's repository.
fn restic_check(repo: &Path, password: &str) {
    let out = match Command::new("restic")
        .args(["--no-cache", "--repo"])
        .arg(repo)
        .arg("check")
        .env("RESTIC_PASSWORD", password)
        .output()
    {
        Ok(out) => out,
        Err(err) if std::env::var_os("SIETCH_REQUIRE_RESTIC").is_none() => {
            eprintln!("skipping plain restic: {err}");
            return;
        }
        Err(err) => panic!("restic is required here: {err}"),
    };
    assert!(
        out.status.success(),
        "restic check failed:\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
