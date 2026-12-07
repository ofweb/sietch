//! M3 end to end: the real `sietch daemon` and CLI on an injected clock and
//! injected conditions (`SIETCH_TEST_CLOCK`, `SIETCH_TEST_CONDITIONS`).
//!
//! Plans run on schedule, a missed run catches up once after a simulated
//! sleep, a plan waits for AC power, the paused queue is reordered and a job
//! cancelled, and a daemon killed mid-backup resumes its queue. Every
//! repository passes plain `restic check` at the end.

mod common;

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

/// Monday 5 January 2026, 00:00 UTC.
const T0: i64 = 1_767_571_200;
const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;
const MIB: usize = 1024 * 1024;

const DESTINATIONS: &str = r#"[device]
id = "laptop"

[destination.a]
plugin = "local"
path = "~/backups/a"
password = "env://A_PASSWORD"

[destination.b]
plugin = "local"
path = "~/backups/b"
password = "env://B_PASSWORD"
"#;

const PLANS: &str = r#"
[plan.docs]
destination = "a"
schedule = "hourly"

[plan.photos]
destination = "b"
schedule = "daily 02:00"

# Only on AC power.
[plan.laptop]
destination = "a"
schedule = "hourly"
when = { ac_power = true }

[plan.one]
destination = "a"
schedule = "manual"

[plan.two]
destination = "a"
schedule = "manual"

[plan.three]
destination = "a"
schedule = "manual"

[plan.big]
destination = "b"
schedule = "manual"

[[rule]]
name = "documents"
match = "glob:~/docs/**"
action = "include"
to = ["docs", "laptop", "one", "two", "three"]

[[rule]]
name = "photos"
match = "glob:~/photos/**"
action = "include"
to = ["photos"]

[[rule]]
name = "big files"
match = "glob:~/big/**"
action = "include"
to = ["big"]
"#;

/// Reading runs at 8 MiB a second, so the 24 MiB `big` plan takes three.
const READ_LIMIT: &str = "8388608";

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("sietch-daemon-e2e-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let write = |path: &str, bytes: &[u8]| {
            let path = root.join("home").join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        };
        write("docs/notes.md", b"notes");
        write("docs/plans/2026.md", b"plans");
        write("photos/cat.jpg", b"meow");
        for file in 0..12 {
            write(&format!("big/{file:02}.bin"), &noise(file, 2 * MIB));
        }
        fs::create_dir_all(root.join("home/backups")).unwrap();
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(root.join("config/sietch.toml"), DESTINATIONS).unwrap();
        let sandbox = Self(root);
        sandbox.set_clock(T0);
        sandbox.set_conditions(r#"{"ac_power": false}"#);
        sandbox
    }

    fn environment(&self, command: &mut Command) {
        command
            .env("HOME", self.0.join("home"))
            .env("SIETCH_CONFIG_DIR", self.0.join("config"))
            .env("SIETCH_HOME", self.0.join("data"))
            .env("XDG_RUNTIME_DIR", self.0.join("run"));
    }

    fn daemon(&self) -> common::Daemon {
        common::Daemon::start(&self.0.join("run/sietch/sietch.sock"), |command| {
            self.daemon_environment(command);
        })
    }

    fn daemon_environment(&self, command: &mut Command) {
        self.environment(command);
        command
            .env("A_PASSWORD", "secret-a")
            .env("B_PASSWORD", "secret-b")
            .env("TZ", "UTC")
            .env("SIETCH_TEST_CLOCK", self.0.join("clock"))
            .env("SIETCH_TEST_CONDITIONS", self.0.join("conditions.json"))
            .env("SIETCH_TEST_READ_LIMIT", READ_LIMIT);
    }

    fn set_clock(&self, secs: i64) {
        fs::write(self.0.join("clock"), secs.to_string()).unwrap();
    }

    fn set_conditions(&self, json: &str) {
        fs::write(self.0.join("conditions.json"), json).unwrap();
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sietch"));
        self.environment(&mut command);
        command.args(args);
        command
    }

    fn sietch(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    /// Runs a command that must succeed, and parses its JSON.
    fn json(&self, args: &[&str]) -> Value {
        let out = self.sietch(args);
        assert!(out.status.success(), "{args:?}: {}", text(&out.stderr));
        serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|err| panic!("{args:?}: {err}: {}", text(&out.stdout)))
    }

    /// Succeeded runs of `plan`; none may have failed.
    fn runs(&self, plan: &str) -> usize {
        self.json(&["queue", "--json"])["finished"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|job| job["kind"] == "run" && job["plan"] == plan)
            .inspect(|job| {
                assert!(
                    job["state"] == "succeeded" || job["state"] == "cancelled",
                    "{job}"
                );
            })
            .filter(|job| job["state"] == "succeeded")
            .count()
    }

    fn plan(&self, plan: &str) -> Value {
        self.json(&["status", "--json"])["plans"]
            .as_array()
            .unwrap()
            .iter()
            .find(|view| view["plan"] == plan)
            .unwrap_or_else(|| panic!("no plan `{plan}` in the status"))
            .clone()
    }

    /// Waits until the queue has nothing running or startable, then checks
    /// how often each plan has run.
    fn settle(&self, expected: &[(&str, usize)]) {
        wait_until("the expected runs", || {
            let queue = self.json(&["queue", "--json"]);
            let startable = queue["waiting"]
                .as_array()
                .unwrap()
                .iter()
                .any(|job| job["blocked"]["reason"] != "unmet");
            queue["running"].as_array().unwrap().is_empty()
                && !startable
                && expected.iter().all(|(plan, n)| self.runs(plan) == *n)
        });
        // Long enough for several ticks: nothing more runs.
        std::thread::sleep(Duration::from_millis(600));
        for (plan, n) in expected {
            assert_eq!(self.runs(plan), *n, "runs of `{plan}`");
        }
    }

    /// This device's repository in a destination.
    fn repo(&self, destination: &str) -> PathBuf {
        self.0.join("home/backups").join(destination).join("laptop")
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

/// Bytes that neither compress nor deduplicate.
fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut bytes = Vec::with_capacity(len + 8);
    while bytes.len() < len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        bytes.extend_from_slice(&state.to_le_bytes());
    }
    bytes.truncate(len);
    bytes
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `sietch queue wait <job> --json` in the background, its lines as they
/// come with when they came.
fn follow(sandbox: &Sandbox, job: u64) -> std::thread::JoinHandle<Vec<(Instant, Value)>> {
    let mut child = sandbox
        .command(&["queue", "wait", &job.to_string(), "--json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        let lines = BufReader::new(stdout)
            .lines()
            .map_while(Result::ok)
            .map(|line| (Instant::now(), serde_json::from_str(&line).unwrap()))
            .collect();
        let _ = child.wait();
        lines
    })
}

fn event<'a>(lines: &'a [(Instant, Value)], name: &str) -> &'a (Instant, Value) {
    lines
        .iter()
        .find(|(_, line)| line["event"] == name)
        .unwrap_or_else(|| panic!("no `{name}` event in {lines:?}"))
}

fn queued(sandbox: &Sandbox, plan: &str) -> u64 {
    let queued = sandbox.json(&["run", plan, "--json"]);
    queued["job"]["id"].as_u64().unwrap()
}

fn restic_check(repo: &Path, password: &str) {
    match Command::new("restic")
        .args(["--no-cache", "--repo"])
        .arg(repo)
        .args(["check", "--read-data"])
        .env("RESTIC_PASSWORD", password)
        .output()
    {
        Ok(out) => assert!(
            out.status.success() && text(&out.stdout).contains("no errors were found"),
            "{}{}",
            text(&out.stdout),
            text(&out.stderr)
        ),
        Err(err) if std::env::var_os("SIETCH_REQUIRE_RESTIC").is_none() => {
            eprintln!("skipping the plain restic check: {err}");
        }
        Err(err) => panic!("restic is required here: {err}"),
    }
}

#[test]
fn the_daemon_on_an_injected_clock() {
    let sandbox = Sandbox::new();
    let daemon = sandbox.daemon();
    for destination in ["a", "b"] {
        let out = sandbox.sietch(&["dest", "init", destination]);
        assert!(out.status.success(), "{}", text(&out.stderr));
    }

    // A second daemon for the same home refuses to start.
    let mut second = Command::new(env!("CARGO_BIN_EXE_sietch"));
    sandbox.daemon_environment(&mut second);
    let out = second.arg("daemon").output().unwrap();
    assert!(!out.status.success());
    assert!(
        text(&out.stderr).contains("another sietch daemon is already running"),
        "{}",
        text(&out.stderr)
    );

    // The daemon picks up new plans. Those that never ran are due at once;
    // `laptop` waits for AC power.
    let config = sandbox.0.join("config/sietch.toml");
    fs::write(&config, format!("{DESTINATIONS}{PLANS}")).unwrap();
    sandbox.settle(&[("docs", 1), ("photos", 1), ("laptop", 0)]);
    let docs = sandbox.plan("docs");
    assert_eq!(docs["last_success"], T0);
    assert_eq!(docs["next"]["at"], T0 + HOUR, "{docs}");
    let photos = sandbox.plan("photos");
    assert_eq!(photos["next"]["at"], T0 + 2 * HOUR, "{photos}");
    let laptop = sandbox.plan("laptop");
    assert_eq!(laptop["job"]["state"], "waiting", "{laptop}");
    assert_eq!(laptop["job"]["blocked"]["reason"], "unmet", "{laptop}");

    // Plans run on schedule.
    sandbox.set_clock(T0 + 30 * 60);
    sandbox.settle(&[("docs", 1), ("photos", 1)]);
    sandbox.set_clock(T0 + HOUR);
    sandbox.settle(&[("docs", 2), ("photos", 1)]);
    sandbox.set_clock(T0 + 2 * HOUR);
    sandbox.settle(&[("docs", 3), ("photos", 2)]);

    // Asleep for three days: each plan catches up once.
    let woke = T0 + 3 * DAY + 2 * HOUR + 30 * 60;
    sandbox.set_clock(woke);
    sandbox.settle(&[("docs", 4), ("photos", 3), ("laptop", 0)]);
    assert_eq!(sandbox.plan("docs")["next"]["at"], woke + HOUR);
    assert_eq!(
        sandbox.plan("photos")["next"]["at"],
        T0 + 4 * DAY + 2 * HOUR
    );

    // On AC power, `laptop` runs.
    sandbox.set_conditions(r#"{"ac_power": true}"#);
    sandbox.settle(&[("docs", 4), ("photos", 3), ("laptop", 1)]);

    // The paused queue is reordered and a job cancelled.
    assert!(sandbox.sietch(&["queue", "pause"]).status.success());
    let one = queued(&sandbox, "one");
    let two = queued(&sandbox, "two");
    let three = queued(&sandbox, "three");
    assert!(
        sandbox
            .sietch(&["queue", "move", &three.to_string(), "next"])
            .status
            .success()
    );
    assert!(
        sandbox
            .sietch(&["queue", "cancel", &two.to_string()])
            .status
            .success()
    );
    let queue = sandbox.json(&["queue", "--json"]);
    assert_eq!(queue["paused"], true);
    let waiting: Vec<u64> = queue["waiting"]
        .as_array()
        .unwrap()
        .iter()
        .map(|job| job["id"].as_u64().unwrap())
        .collect();
    assert_eq!(waiting, [three, one]);
    let (follow_one, follow_three) = (follow(&sandbox, one), follow(&sandbox, three));
    // Both followers are listening before anything starts.
    std::thread::sleep(Duration::from_millis(300));
    assert!(sandbox.sietch(&["queue", "resume"]).status.success());
    let (one_lines, three_lines) = (follow_one.join().unwrap(), follow_three.join().unwrap());
    assert_eq!(event(&one_lines, "finished").1["job"]["state"], "succeeded");
    assert_eq!(
        event(&three_lines, "finished").1["job"]["state"],
        "succeeded"
    );
    // Three, moved first, started first; one started when it finished, as
    // they share a destination.
    assert!(event(&three_lines, "started").0 < event(&one_lines, "started").0);
    let finished = sandbox.json(&["queue", "--json"])["finished"].clone();
    let job_two = finished
        .as_array()
        .unwrap()
        .iter()
        .find(|job| job["id"] == two)
        .unwrap();
    assert_eq!(job_two["state"], "cancelled");
    assert!(job_two.get("started_at").is_none(), "{job_two}");
    assert_eq!(sandbox.runs("two"), 0);

    // Killed in the middle of a backup, the daemon resumes its queue.
    let big = queued(&sandbox, "big");
    let mut watch = sandbox
        .command(&["queue", "wait", &big.to_string(), "--json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    for line in BufReader::new(watch.stdout.take().unwrap()).lines() {
        let line: Value = serde_json::from_str(&line.unwrap()).unwrap();
        if line["event"] == "progress" && line["progress"]["bytes_read"].as_u64() >= Some(8 << 20) {
            break;
        }
        assert_ne!(line["event"], "finished", "{line}");
    }
    daemon.kill();
    // The follower loses the daemon, and `big` has no snapshot yet: `b`
    // holds `photos`' three.
    assert!(!watch.wait().unwrap().success());
    let snapshots_in_b = || {
        fs::read_dir(sandbox.repo("b").join("snapshots"))
            .unwrap()
            .count()
    };
    assert_eq!(snapshots_in_b(), 3);

    let _daemon = sandbox.daemon();
    let queue = sandbox.json(&["queue", "--json"]);
    let resumed = queue["running"]
        .as_array()
        .unwrap()
        .iter()
        .chain(queue["waiting"].as_array().unwrap())
        .find(|job| job["id"] == big)
        .unwrap_or_else(|| panic!("job {big} isn't in the queue: {queue}"))
        .clone();
    assert_eq!(resumed["interrupted"], true, "{resumed}");
    let out = sandbox.sietch(&["queue", "wait", &big.to_string(), "--json"]);
    assert!(
        out.status.success(),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    let last: Value = serde_json::from_str(text(&out.stdout).lines().last().unwrap()).unwrap();
    assert_eq!(last["job"]["state"], "succeeded", "{last}");
    assert_eq!(last["job"]["result"]["files_new"], 12, "{last}");
    sandbox.settle(&[
        ("docs", 4),
        ("photos", 3),
        ("laptop", 1),
        ("one", 1),
        ("two", 0),
        ("three", 1),
        ("big", 1),
    ]);

    assert_eq!(snapshots_in_b(), 4);
    restic_check(&sandbox.repo("a"), "secret-a");
    restic_check(&sandbox.repo("b"), "secret-b");
}
