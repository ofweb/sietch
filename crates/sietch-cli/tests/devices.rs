//! M5 end to end: two simulated computers join one setup through a shared
//! destination folder. Each shows the other's status and files while the
//! other's daemon is stopped; a rule changed for one device on the other
//! applies after a sync; two edits of the same setting end the same on
//! both; records from a device that wasn't invited, or was removed, don't
//! count; and a device that stops running shows as stale.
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
password = "env://NAS_PASSWORD"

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
            .env("SIETCH_TEST_CLOCK", self.root.join("clock"))
            .env("NAS_PASSWORD", "nas pw");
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

    fn write(&self, file: &str, contents: &str) {
        let path = self.home().join("Documents").join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    fn documents(&self) -> String {
        format!("{}/Documents", self.home().display())
    }

    /// The devices this one lists, by name: role, and whether stale and
    /// removed.
    fn devices(&self) -> Vec<(String, Value, bool, bool)> {
        self.json(&["devices"])["devices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| {
                (
                    d["device"].as_str().unwrap().to_owned(),
                    d["role"].clone(),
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
fn two_computers_share_one_setup() {
    let dir = tempfile::tempdir().unwrap();
    let nas = dir.path().join("nas");
    fs::create_dir_all(&nas).unwrap();
    let laptop = Device::new(dir.path().join("laptop"), &laptop_config(&nas));
    let laptop_daemon = laptop.daemon();
    laptop.sietch(&["dest", "init", "nas"]);
    laptop.write("laptop.txt", "from the laptop");
    laptop.sietch(&["run", "docs", "--wait"]);

    // The laptop invites the desk, and becomes the administrator.
    let devices = laptop.devices();
    assert_eq!(devices.len(), 1);
    assert!(devices[0].1.is_null(), "no administrator yet: {devices:?}");
    laptop.sietch(&["invite", "desk", "--out", "invite.toml"]);
    let invite = laptop.root.join("invite.toml");
    let text = fs::read_to_string(&invite).unwrap();
    assert!(text.contains("administrator = \"laptop\""), "{text}");
    assert!(!text.contains("nas pw"), "an invite holds no password");
    assert_eq!(
        fs::metadata(&invite).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let view = laptop.json(&["devices"]);
    assert_eq!(view["administrator"], "laptop");
    assert_eq!(view["invited"][0], "desk");

    // The desk starts from nothing and joins.
    let desk = Device::new(dir.path().join("desk"), "# a new computer\n");
    let desk_daemon = desk.daemon();
    desk.sietch(&["join", invite.to_str().unwrap()]);
    let config = fs::read_to_string(desk.config_file()).unwrap();
    assert!(config.contains("id = \"desk\"") && config.contains("[destination.nas]"));
    let synced = desk.sync();
    assert_eq!(about(&synced, "laptop")["problem"], Value::Null);

    // An intruder with the password, but no invite, writes records too.
    let intruder = Device::new(
        dir.path().join("intruder"),
        &laptop_config(&nas).replace("id = \"laptop\"", "id = \"intruder\""),
    );
    let intruder_daemon = intruder.daemon();
    intruder.write("intruder.txt", "not invited");
    intruder.sietch(&["run", "docs", "--wait"]);
    intruder.sync();

    // The laptop checks the desk's join proof and adds it; the intruder's
    // records don't count.
    let synced = laptop.sync();
    assert_eq!(
        about(&synced, "desk")["problem"],
        Value::Null,
        "{synced:#?}"
    );
    assert!(
        about(&synced, "intruder")["ignored"]
            .as_str()
            .unwrap()
            .contains("isn't a member"),
        "{synced:#?}"
    );
    let members: Vec<_> = laptop.devices().into_iter().map(|d| (d.0, d.1)).collect();
    assert_eq!(
        members,
        [
            ("desk".to_owned(), Value::from("member")),
            ("laptop".to_owned(), Value::from("administrator")),
        ]
    );
    assert_eq!(
        laptop.json(&["ls", &intruder.documents(), "--device", "intruder"]),
        Value::Array(Vec::new())
    );

    // The desk reads the member list, and ignores the intruder too.
    let synced = desk.sync();
    assert!(
        about(&synced, "intruder")["ignored"].is_string(),
        "{synced:#?}"
    );
    assert_eq!(desk.json(&["devices"])["administrator"], "laptop");
    drop(intruder_daemon);

    // The desk backs up its own documents.
    let config = fs::read_to_string(desk.config_file()).unwrap();
    fs::write(desk.config_file(), config + DESK_PLANS).unwrap();
    desk.write("desk.txt", "from the desk");
    desk.sietch(&["run", "docs", "--wait"]);
    desk.sync();
    laptop.sync();
    desk.sync();

    // The laptop disables one of the desk's rules; it applies there after
    // a sync.
    let rules = laptop.json(&["rules", "ls", "--device", "desk"]);
    assert_eq!(rules[0]["enabled"], true, "{rules:#}");
    laptop.sietch(&["rules", "disable", "documents", "--device", "desk"]);
    assert_eq!(
        laptop.json(&["rules", "ls", "--device", "desk"])[0]["enabled"],
        false
    );
    laptop.sync();
    desk.sync();
    assert_eq!(desk.json(&["rules", "ls"])[0]["enabled"], false);
    assert!(
        fs::read_to_string(desk.config_file())
            .unwrap()
            .contains("enabled = false")
    );
    // The desk's daemon uses it: with its only rule off, the plan selects
    // nothing.
    let out = desk.try_sietch(&["run", "docs", "--wait"]);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("selects nothing"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Two edits of the same file: the newer one ends up on both, whichever
    // syncs first.
    let same_on_both = |expected: &str| {
        laptop.sync();
        desk.sync();
        laptop.sync();
        let here = fs::read_to_string(desk.config_file()).unwrap();
        let there = laptop.json(&["config", "show", "sietch.toml", "--device", "desk"]);
        assert_eq!(there["files"][0]["text"], here.as_str());
        assert!(here.contains(expected), "{here}");
    };
    let base = fs::read_to_string(desk.config_file()).unwrap();
    desk.set_clock(T + 100);
    fs::write(desk.config_file(), format!("{base}# the desk's edit\n")).unwrap();
    desk.sync();
    laptop.set_clock(T + 200);
    laptop.sietch(&[
        "config",
        "set",
        "sietch.toml",
        "--device",
        "desk",
        "--text",
        &format!("{base}# the laptop's edit\n"),
    ]);
    same_on_both("the laptop's edit");
    laptop.set_clock(T + 300);
    laptop.sietch(&[
        "config",
        "set",
        "sietch.toml",
        "--device",
        "desk",
        "--text",
        &format!("{base}# the laptop's second edit\n"),
    ]);
    desk.set_clock(T + 400);
    fs::write(
        desk.config_file(),
        format!("{base}# the desk's second edit\n"),
    )
    .unwrap();
    same_on_both("the desk's second edit");
    // Only the administrator changes another device's settings.
    let out = desk.try_sietch(&["rules", "disable", "documents", "--device", "laptop"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("administrator"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Only the administrator cleans up: the desk's own plan too, by the
    // desk's retention, among the desk's snapshots.
    desk.sietch(&["rules", "enable", "documents"]);
    desk.write("more.txt", "a second run");
    desk.sietch(&["run", "docs", "--wait"]);
    let out = desk.try_sietch(&["cleanup", "docs"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("administrator, `laptop`"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    desk.sync();
    laptop.sync();
    laptop.sietch(&["cleanup", "docs", "--device", "desk", "--wait"]);
    let hosts = |device: &Device| -> Vec<String> {
        let mut hosts: Vec<String> = device
            .json(&["snapshots"])
            .as_array()
            .unwrap()
            .iter()
            .map(|snap| snap["host"].as_str().unwrap().to_owned())
            .collect();
        hosts.sort();
        hosts
    };
    let left = hosts(&laptop);
    assert_eq!(
        left.iter().filter(|host| *host == "desk").count(),
        1,
        "{left:?}"
    );
    assert!(left.iter().any(|host| host == "laptop"), "{left:?}");
    desk.sync();

    // Each shows the other's status and files while the other's daemon is
    // stopped.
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

    // The laptop removes the desk: what the desk writes from then on
    // doesn't count.
    let desk_daemon = desk.daemon();
    laptop.sietch(&["devices", "rm", "desk"]);
    desk.sync();
    desk.write("later.txt", "after the removal");
    desk.sietch(&["run", "docs", "--wait"]);
    desk.sync();
    let synced = laptop.sync();
    assert!(
        about(&synced, "desk")["ignored"]
            .as_str()
            .unwrap()
            .contains("removed"),
        "{synced:#?}"
    );
    assert_eq!(
        names(&laptop.json(&["ls", &desk.documents(), "--device", "desk"])),
        ["desk.txt", "more.txt"]
    );
    let removed = laptop.devices();
    assert!(removed.iter().any(|d| d.0 == "desk" && d.3), "{removed:?}");

    drop(desk_daemon);
    drop(laptop_daemon);
    restic_check(&nas, "nas pw");
}

/// Plain restic reads the repository the devices share.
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
