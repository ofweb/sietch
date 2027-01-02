//! M9 end to end: safety and notifications. Overwriting a folder with
//! random bytes on the laptop holds the run; the desk's inbox shows it;
//! cleanup keeps every snapshot before it until it's released. A failing
//! plan raises one inbox item and one notification, not one per run. A
//! fake healthchecks server gets each run's ping. Checks pass on their
//! own schedule and fail on a damaged repository.
#![cfg(unix)]

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

const T: i64 = 1_767_571_200;
const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;

fn laptop_config(nas: &Path, pings: &str) -> String {
    format!(
        r#"[device]
id = "laptop"

[safety]
share = 50
files = 5

[destination.nas]
plugin   = "local"
path     = "{nas}"

[plan.docs]
destination = "nas"
schedule    = "manual"
retention   = {{ last = 1 }}
ping        = "{pings}/docs"

[plan.broken]
destination = "nas"
schedule    = "manual"
ping        = "{pings}/broken"

[[rule]]
name   = "documents"
match  = "glob:~/Documents/**"
action = "include"
to     = ["docs"]
"#,
        nas = nas.display()
    )
}

struct Device {
    root: PathBuf,
}

impl Device {
    fn new(root: PathBuf, config: &str) -> Self {
        fs::create_dir_all(root.join("config")).unwrap();
        fs::create_dir_all(root.join("home/Documents")).unwrap();
        fs::write(root.join("config/sietch.toml"), config).unwrap();
        Self::set_clock(&root, T);
        Self { root }
    }

    fn set_clock(root: &Path, at: i64) {
        fs::write(root.join("clock"), at.to_string()).unwrap();
    }

    fn at(&self, at: i64) {
        Self::set_clock(&self.root, at);
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn environment(&self, command: &mut Command) {
        command
            .env("HOME", self.home())
            .env("SIETCH_CONFIG_DIR", self.root.join("config"))
            .env("SIETCH_HOME", self.root.join("data"))
            .env("XDG_RUNTIME_DIR", self.root.join("run"))
            .env("SIETCH_TEST_CLOCK", self.root.join("clock"))
            .env("SIETCH_NOTIFY_LOG", self.root.join("notifications"))
            .env("SIETCH_UI_LISTEN", "127.0.0.1:0");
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

    fn sietch(&self, args: &[&str]) -> String {
        let out = self.try_sietch(args);
        assert!(
            out.status.success(),
            "sietch {args:?} failed:\n{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        let mut args = args.to_vec();
        args.push("--json");
        serde_json::from_str(&self.sietch(&args)).unwrap()
    }

    fn sync(&self) {
        self.try_sietch(&["sync", "--json"]);
    }

    /// The inbox's items of `kind`.
    fn inbox(&self, kind: &str) -> Vec<Value> {
        self.json(&["inbox"])["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["kind"] == kind)
            .cloned()
            .collect()
    }

    fn notifications(&self) -> Vec<String> {
        fs::read_to_string(self.root.join("notifications"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn snapshots(&self) -> usize {
        self.json(&["snapshots", "--plan", "docs"])
            .as_array()
            .unwrap()
            .len()
    }

    fn document(&self, n: usize) -> PathBuf {
        self.home().join(format!("Documents/note-{n}.txt"))
    }
}

/// A healthchecks.io stand-in: every request's method, path and body.
struct Pings {
    url: String,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Pings {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/ping", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    let line = line.trim_end();
                    if line.is_empty() {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':')
                        && name.eq_ignore_ascii_case("content-length")
                    {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let mut parts = first.split_whitespace();
                let (method, path) = (parts.next().unwrap(), parts.next().unwrap());
                log.lock().unwrap().push(
                    format!("{method} {path} {}", String::from_utf8_lossy(&body))
                        .trim_end()
                        .to_owned(),
                );
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOK");
            }
        });
        Self { url, seen }
    }

    /// Waits for `count` pings: they're sent off the daemon's core.
    fn wait_for(&self, count: usize) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let seen = self.seen.lock().unwrap().clone();
            if seen.len() >= count || Instant::now() > deadline {
                return seen;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Waits until `check` holds, for things the daemon does on its own.
fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Bytes that look like what ransomware leaves: no two files alike.
fn random_bytes(seed: u64, len: usize) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()[0]
        })
        .collect()
}

fn files_below(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files_below(&path));
        } else {
            found.push(path);
        }
    }
    found
}

#[test]
fn cleanup_preserves_a_restorable_backup_from_the_same_second_as_a_hold() {
    let dir = tempfile::tempdir().unwrap();
    let nas = dir.path().join("nas");
    fs::create_dir(&nas).unwrap();
    let pings = Pings::start();
    let laptop = Device::new(dir.path().join("laptop"), &laptop_config(&nas, &pings.url));
    let _daemon = laptop.daemon();
    laptop.sietch(&["dest", "init", "nas"]);
    let originals: Vec<_> = (0..5).map(|n| random_bytes(n, 4096)).collect();
    for (n, bytes) in originals.iter().enumerate() {
        fs::write(laptop.document(n), bytes).unwrap();
    }
    laptop.sietch(&["run", "docs", "--wait"]);
    for n in 0..originals.len() {
        let path = laptop.document(n);
        fs::remove_file(&path).unwrap();
        fs::create_dir(path).unwrap();
    }
    laptop.sietch(&["run", "docs", "--wait"]);
    let runs = laptop.json(&["runs", "--plan", "docs"]);
    assert_eq!(runs[0]["started_at"], runs[1]["started_at"]);
    assert_eq!(runs[0]["held"]["removed"], originals.len());
    let good = runs[1]["snapshot"].as_str().unwrap();

    // Force retention to discard both same-second snapshots unless protected.
    laptop.at(T + HOUR);
    fs::write(laptop.document(5), "later").unwrap();
    laptop.sietch(&["run", "docs", "--wait"]);
    laptop.sietch(&["cleanup", "docs", "--wait"]);
    assert_eq!(laptop.snapshots(), 2);
    let to = dir.path().join("recovered");
    laptop.sietch(&[
        "restore",
        good,
        "--plan",
        "docs",
        "--to",
        to.to_str().unwrap(),
        "--wait",
    ]);
    assert_eq!(files_below(&to).len(), originals.len());
    for (n, bytes) in originals.iter().enumerate() {
        let restored = to.join(laptop.document(n).strip_prefix("/").unwrap());
        assert_eq!(&fs::read(restored).unwrap(), bytes);
    }
}

#[test]
fn a_mass_change_is_held_until_released_and_problems_are_told_once() {
    let dir = tempfile::tempdir().unwrap();
    let nas = dir.path().join("nas");
    fs::create_dir_all(&nas).unwrap();
    let pings = Pings::start();

    // The laptop and the desk pair.
    let laptop = Device::new(dir.path().join("laptop"), &laptop_config(&nas, &pings.url));
    let _laptop_daemon = laptop.daemon();
    laptop.sietch(&["dest", "init", "nas"]);
    laptop.sietch(&["invite", "desk", "--out", "invite.toml"]);
    let invite = laptop.root.join("invite.toml");
    let desk = Device::new(dir.path().join("desk"), "# a new computer\n");
    let _desk_daemon = desk.daemon();
    desk.sietch(&["join", invite.to_str().unwrap()]);
    desk.sietch(&["dest", "init", "nas"]);
    laptop.sync();
    desk.sync();
    laptop.sync();

    // Two ordinary runs: neither is held, and each pings.
    for n in 0..20 {
        fs::write(laptop.document(n), format!("note {n}")).unwrap();
    }
    laptop.sietch(&["run", "docs", "--wait"]);
    laptop.at(T + HOUR);
    fs::write(laptop.document(0), "note 0, edited").unwrap();
    laptop.sietch(&["run", "docs", "--wait"]);
    assert_eq!(
        pings.wait_for(2),
        ["POST /ping/docs", "POST /ping/docs"],
        "a successful run pings the URL"
    );
    assert!(laptop.inbox("run_held").is_empty());

    // Every document overwritten with random bytes: the run is held.
    laptop.at(T + 2 * HOUR);
    for n in 0..20 {
        fs::write(laptop.document(n), random_bytes(n as u64, 4096)).unwrap();
    }
    let out = laptop.sietch(&["run", "docs", "--wait"]);
    assert!(out.contains("held: 20 of the plan's 20 files"), "{out}");
    let runs = laptop.json(&["runs", "--plan", "docs"]);
    let held = &runs[0];
    assert_eq!(held["held"]["changed"], 20, "{runs:#}");
    assert_eq!(held["held"]["before"], 20, "{runs:#}");
    assert!(runs[1]["held"].is_null(), "{runs:#}");
    let held_run = held["run"].as_u64().unwrap();
    let held_number = held_run.to_string();

    // The laptop's inbox shows it, and so does the desk's, once it syncs;
    // the laptop's person was told.
    let items = laptop.inbox("run_held");
    assert_eq!(items.len(), 1, "{items:#?}");
    assert_eq!(items[0]["run"], held_run);
    assert_eq!(items[0]["changed"], 20);
    eventually("the held run's notification", || {
        laptop
            .notifications()
            .iter()
            .any(|n| n.starts_with(&format!("Run {held_run} of `docs` is held")))
    });
    laptop.sync();
    desk.sync();
    let items = desk.inbox("run_held");
    assert_eq!(items.len(), 1, "{items:#?}");
    assert_eq!(items[0]["device"], "laptop");
    assert_eq!(items[0]["run"], held_run);
    eventually("the desk's notification of the laptop's held run", || {
        desk.notifications()
            .iter()
            .any(|n| n.starts_with(&format!("Run {held_run} of `docs` on laptop is held")))
    });
    // Only the laptop can release it.
    assert!(
        !desk
            .try_sietch(&["runs", "release", &held_number])
            .status
            .success()
    );

    // Cleanup keeps every snapshot from before the held run, whatever the
    // retention says (the last one).
    assert_eq!(laptop.snapshots(), 3);
    let out = laptop.sietch(&["cleanup", "docs", "--wait"]);
    assert!(
        out.contains("Kept 2 snapshots more from before a held run"),
        "{out}"
    );
    assert_eq!(laptop.snapshots(), 3);

    // Released, cleanup goes by the retention again, and the alert is gone
    // on both devices.
    laptop.sietch(&["runs", "release", &held_number]);
    assert!(
        !laptop
            .try_sietch(&["runs", "release", &held_number])
            .status
            .success()
    );
    assert!(laptop.inbox("run_held").is_empty());
    laptop.sietch(&["cleanup", "docs", "--wait"]);
    assert_eq!(laptop.snapshots(), 1);
    laptop.sync();
    desk.sync();
    assert!(desk.inbox("run_held").is_empty());
    let runs = laptop.json(&["runs", "--plan", "docs"]);
    assert!(runs[0]["held"]["released_at"].is_number(), "{runs:#}");

    // A plan that fails three times is one inbox item, told once, and
    // pings `/fail` each time with what went wrong.
    for hour in 3..6 {
        laptop.at(T + hour * HOUR);
        assert!(
            !laptop
                .try_sietch(&["run", "broken", "--wait"])
                .status
                .success()
        );
    }
    let failing = laptop.inbox("plan_failed");
    assert_eq!(failing.len(), 1, "{failing:#?}");
    assert_eq!(failing[0]["plan"], "broken");
    assert_eq!(failing[0]["failures"], 3);
    assert_eq!(failing[0]["since"], T + 3 * HOUR);
    let fails: Vec<String> = pings
        .wait_for(5)
        .into_iter()
        .filter(|p| p.starts_with("POST /ping/broken/fail"))
        .collect();
    assert_eq!(fails.len(), 3, "{fails:?}");
    assert!(fails[0].contains("selects nothing to back up"), "{fails:?}");
    eventually("the failing plan's notification", || {
        laptop
            .notifications()
            .iter()
            .any(|n| n.starts_with("Backups of `broken` are failing"))
    });
    let told = laptop
        .notifications()
        .iter()
        .filter(|n| n.contains("`broken`"))
        .count();
    assert_eq!(told, 1, "{:?}", laptop.notifications());
    laptop.sync();
    desk.sync();
    let failing = desk.inbox("plan_failed");
    assert_eq!(failing.len(), 1, "{failing:#?}");
    assert_eq!(failing[0]["device"], "laptop");

    // A week after the laptop first knew the destination, it checks its
    // repository there on its own, and it's whole.
    laptop.at(T + 8 * DAY);
    eventually("a scheduled check", || {
        let queue = laptop.json(&["queue"]);
        queue["finished"].as_array().unwrap().iter().any(|job| {
            job["kind"] == "check" && job["destination"] == "nas" && job["state"] == "succeeded"
        })
    });
    assert!(laptop.inbox("check_failed").is_empty());

    // Damaged packs fail a check that reads them back, which raises an
    // alert.
    for pack in files_below(&nas.join("laptop/data")) {
        let mut bytes = fs::read(&pack).unwrap();
        bytes[0] ^= 0xff;
        fs::write(&pack, bytes).unwrap();
    }
    let out = laptop.try_sietch(&["dest", "check", "nas", "--read-data", "--wait"]);
    assert!(!out.status.success());
    let failed = laptop.inbox("check_failed");
    assert_eq!(failed.len(), 1, "{failed:#?}");
    assert_eq!(failed[0]["destination"], "nas");
    eventually("the failed check's notification", || {
        laptop
            .notifications()
            .iter()
            .any(|n| n.starts_with("The check of `nas` found problems"))
    });
}
