//! M4 end to end: a device backs up several times with changes in between,
//! loses its local data, and rebuilds the same catalog from the records in
//! its destinations alone. A second device pairs with it, reads its
//! catalog, and refuses a tampered record and one out of order.
#![cfg(unix)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

const PASSWORDS: [(&str, &str); 2] = [("NAS_PASSWORD", "nas pw"), ("USB_PASSWORD", "usb pw")];

fn config(device: &str, mnt: &Path, plans: bool) -> String {
    let mut config = format!(
        r#"[device]
id = "{device}"

[destination.nas]
plugin   = "local"
path     = "{nas}"
password = "env://NAS_PASSWORD"

[destination.usb]
plugin   = "local"
path     = "{usb}"
password = "env://USB_PASSWORD"
"#,
        nas = mnt.join("nas").display(),
        usb = mnt.join("usb").display(),
    );
    if plans {
        config.push_str(
            r#"
[plan.docs]
destination = "nas"
schedule    = "manual"

[plan.docs-usb]
destination = "usb"
schedule    = "manual"

[[rule]]
name   = "documents"
match  = "glob:~/Documents/**"
action = "include"
to     = ["docs", "docs-usb"]
"#,
        );
    }
    config
}

/// One device: its home, config, data and socket in a folder of its own.
struct Device {
    root: PathBuf,
}

impl Device {
    fn new(root: PathBuf, config: &str) -> Self {
        fs::create_dir_all(root.join("config")).unwrap();
        fs::create_dir_all(root.join("home/Documents")).unwrap();
        fs::write(root.join("config/sietch.toml"), config).unwrap();
        Self { root }
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    fn environment(&self, command: &mut Command) {
        command
            .env("HOME", self.home())
            .env("SIETCH_CONFIG_DIR", self.root.join("config"))
            .env("SIETCH_HOME", self.data())
            .env("XDG_RUNTIME_DIR", self.root.join("run"))
            .envs(PASSWORDS);
    }

    fn daemon(&self) -> common::Daemon {
        common::Daemon::start(&self.root.join("run/sietch/sietch.sock"), |command| {
            self.environment(command);
        })
    }

    fn try_sietch(&self, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sietch"));
        self.environment(&mut command);
        command.args(args).output().unwrap()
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

    fn write(&self, file: &str, contents: &str) {
        let path = self.home().join("Documents").join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    fn path(&self, file: &str) -> String {
        format!("{}/Documents/{file}", self.home().display())
    }

    /// What the catalog says: each plan's status, folders listed, and
    /// files' histories.
    fn catalog(&self) -> Value {
        let status = self.json(&["status"]);
        let plans: Vec<Value> = status["plans"]
            .as_array()
            .unwrap()
            .iter()
            .map(|plan| {
                serde_json::json!({
                    "plan": plan["plan"],
                    "last_attempt": plan["last_attempt"],
                    "last_success": plan["last_success"],
                    "failures": plan["failures"],
                    "last_error": plan["last_error"],
                })
            })
            .collect();
        let documents = self.path("");
        let documents = documents.trim_end_matches('/');
        serde_json::json!({
            "plans": plans,
            "documents": self.json(&["ls", documents]),
            "sub": self.json(&["ls", &self.path("sub")]),
            "only usb": self.json(&["ls", documents, "--plan", "docs-usb"]),
            "a.txt": self.json(&["history", &self.path("a.txt"), "--plan", "docs"]),
            "b.txt": self.json(&["history", &self.path("b.txt")]),
            "sub/": self.json(&["history", &self.path("sub")]),
        })
    }
}

/// The sequence numbers of a device's records in a destination.
fn records(dir: &Path) -> Vec<u64> {
    let mut sequences: Vec<u64> = fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| {
            let name = entry.unwrap().file_name().into_string().unwrap();
            name.split('.').next().unwrap().parse().ok()
        })
        .collect();
    sequences.sort_unstable();
    sequences
}

fn record_file(dir: &Path, sequence: u64) -> PathBuf {
    for name in [
        format!("{sequence:016}.rec"),
        format!("{sequence:016}.checkpoint.rec"),
    ] {
        if dir.join(&name).exists() {
            return dir.join(name);
        }
    }
    panic!("no record {sequence} in {}", dir.display());
}

/// Plain restic, or `None` when it isn't installed and not required.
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

fn synced_ok(device: &Device) -> Value {
    let out = device.try_sietch(&["sync", "--json"]);
    let synced: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(out.status.success(), "sync had problems: {synced:#}");
    synced
}

#[test]
fn a_device_rebuilds_its_catalog_from_the_destinations() {
    let dir = tempfile::tempdir().unwrap();
    let mnt = dir.path().join("mnt");
    fs::create_dir_all(mnt.join("nas")).unwrap();
    fs::create_dir_all(mnt.join("usb")).unwrap();
    let laptop = Device::new(dir.path().join("laptop"), &config("laptop", &mnt, true));

    let daemon = laptop.daemon();
    laptop.sietch(&["dest", "init", "nas"]);
    laptop.sietch(&["dest", "init", "usb"]);

    // Several runs, with changes in between; sizes change, so a change shows
    // within the same second.
    laptop.write("a.txt", "first");
    laptop.write("b.txt", "bee");
    laptop.write("sub/c.txt", "sea");
    laptop.sietch(&["run", "docs", "--wait"]);
    laptop.sietch(&["run", "docs-usb", "--wait"]);
    laptop.write("a.txt", "second, longer");
    fs::remove_file(laptop.home().join("Documents/b.txt")).unwrap();
    laptop.write("sub/d.txt", "dee");
    laptop.sietch(&["run", "docs", "--wait"]);
    laptop.write("b.txt", "bee is back");
    laptop.sietch(&["run", "docs", "--wait"]);
    // Enough runs that the records pass a checkpoint.
    for run in 0..9 {
        laptop.write("counter", &"x".repeat(run + 1));
        laptop.sietch(&["run", "docs", "--wait"]);
    }
    let synced = synced_ok(&laptop);
    let laptop_records = mnt.join("nas/sietch/laptop");
    let sequences = records(&laptop_records);
    assert!(
        sequences.len() > 20
            && record_file(&laptop_records, 21).ends_with("0000000000000021.checkpoint.rec"),
        "{sequences:?}"
    );
    assert_eq!(records(&mnt.join("usb/sietch/laptop")), sequences);
    assert!(
        synced
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["problem"].is_null())
    );

    let before = laptop.catalog();
    // The catalog says what happened.
    let a = before["a.txt"].as_array().unwrap();
    assert_eq!(a.len(), 2, "{a:?}");
    assert_eq!(a[0]["size"], 5);
    assert_eq!(a[0]["until_run"], 3);
    assert_eq!(a[1]["size"], 14);
    assert!(a[1]["until_run"].is_null());
    let b = before["b.txt"].as_array().unwrap();
    assert_eq!(
        b.len(),
        3,
        "docs and docs-usb's first, then docs' second: {b:?}"
    );
    let names: Vec<&str> = before["documents"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["plan"] == "docs")
        .map(|e| e["path"].as_str().unwrap().rsplit('/').next().unwrap())
        .collect();
    assert_eq!(names, ["a.txt", "b.txt", "counter", "sub"]);
    assert_eq!(before["plans"][0]["failures"], 0);
    assert!(!before["plans"][0]["last_success"].is_null());

    // The device loses its local data, keeping its config and key.
    daemon.kill();
    fs::remove_dir_all(laptop.data()).unwrap();
    let daemon = laptop.daemon();
    synced_ok(&laptop);
    assert_eq!(laptop.catalog(), before);

    // And it carries on where its records left off.
    laptop.write("a.txt", "third and longest");
    laptop.sietch(&["run", "docs", "--wait"]);
    synced_ok(&laptop);
    let more = records(&laptop_records);
    assert!(more.len() > sequences.len(), "{more:?}");

    // Another device pairs with the laptop and reads its catalog. Until it
    // has, the laptop doesn't count its records.
    let desk = Device::new(dir.path().join("desk"), &config("desk", &mnt, false));
    let desk_daemon = desk.daemon();
    desk.sietch(&["dest", "init", "nas"]);
    desk.sietch(&["dest", "init", "usb"]);
    synced_ok(&desk);
    let ignored = synced_ok(&laptop);
    assert!(
        ignored[0]["devices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["device"] == "desk" && d["ignored"] == "it isn't paired with this device"),
        "{ignored:#}"
    );
    let invite = dir.path().join("desk.invite");
    laptop.sietch(&["invite", "desk", "--out", invite.to_str().unwrap()]);
    desk.sietch(&["join", invite.to_str().unwrap()]);
    // The desk can't read the laptop yet: it has no key from it.
    let out = desk.try_sietch(&["sync", "--json"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("hasn't given this device a key"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    // The laptop finds the desk's proof, pairs, and gives it a key.
    synced_ok(&laptop);
    assert!(mnt.join("nas/sietch/laptop/readers/desk").is_file());
    assert!(mnt.join("nas/sietch/desk/readers/laptop").is_file());
    synced_ok(&desk);
    let laptop_documents = laptop.json(&["ls", laptop.path("").trim_end_matches('/')]);
    assert_eq!(
        desk.json(&[
            "ls",
            laptop.path("").trim_end_matches('/'),
            "--device",
            "laptop"
        ]),
        laptop_documents
    );

    // The laptop writes two more records, and they reach the desk damaged:
    // in the nas one is tampered with, in the usb the next one is a copy
    // of it, out of order.
    // (Pairing made records of its own since.)
    let last = *records(&laptop_records).last().unwrap();
    laptop.write("a.txt", "a fourth version");
    laptop.sietch(&["run", "docs", "--wait"]);
    synced_ok(&laptop);
    let newest = records(&laptop_records);
    assert!(newest.contains(&(last + 2)), "{newest:?}");
    let tampered = record_file(&laptop_records, last + 1);
    let mut bytes = fs::read(&tampered).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    fs::write(&tampered, bytes).unwrap();
    let usb_records = mnt.join("usb/sietch/laptop");
    fs::copy(
        record_file(&usb_records, last + 1),
        record_file(&usb_records, last + 2),
    )
    .unwrap();

    let out = desk.try_sietch(&["sync", "--json"]);
    assert!(
        !out.status.success(),
        "a damaged record must be reported: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    let synced: Value = serde_json::from_slice(&out.stdout).unwrap();
    let laptop_in = |dest: &str| -> Value {
        synced
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["destination"] == dest)
            .unwrap()["devices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["device"] == "laptop")
            .unwrap()
            .clone()
    };
    let nas = laptop_in("nas");
    assert!(
        nas["problem"]
            .as_str()
            .unwrap()
            .contains(&format!("record {} is refused", last + 1)),
        "{nas}"
    );
    let usb = laptop_in("usb");
    // The good copy of the first record is read from the usb (in this pass
    // or one just before), and nothing after it.
    assert_eq!(usb["position"], last + 1, "{usb}");
    assert!(
        usb["problem"]
            .as_str()
            .unwrap()
            .contains(&format!("record {} is refused", last + 2)),
        "{usb}"
    );

    drop(desk_daemon);
    drop(daemon);
    // Each device's repository is its own, and plain restic reads it.
    for device in ["laptop", "desk"] {
        restic_check(&mnt.join("nas").join(device), "nas pw");
        restic_check(&mnt.join("usb").join(device), "usb pw");
    }
}
