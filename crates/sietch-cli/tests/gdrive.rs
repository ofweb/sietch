//! M6 end to end: Google Drive as a destination, against a fake Drive.
//! A laptop adds a Drive destination and signs in through the browser
//! flow; it backs up there, pairs with a desk that reads its catalog and
//! restores its files from Drive; cleanup sends files to Drive's trash; a
//! run stopped by the daily upload limit fails saying so, and the next one
//! carries on; and plain restic checks a copy of the repository.
#![cfg(unix)]

mod common;

use std::fs;
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;
use sietch_repo::fake_gdrive::{CLIENT_ID, CLIENT_SECRET, FakeDrive, REFRESH_TOKEN};

const T: i64 = 1_767_571_200;

fn config(device: &str) -> String {
    format!(
        r#"[device]
id = "{device}"

[plan.docs]
destination = "drive"
schedule    = "manual"
retention   = {{ last = 1 }}

[[rule]]
name   = "documents"
match  = "glob:~/Documents/**"
action = "include"
to     = ["docs"]
"#
    )
}

struct Device {
    root: PathBuf,
    drive: String,
}

impl Device {
    fn new(root: PathBuf, config: &str, drive: &FakeDrive) -> Self {
        fs::create_dir_all(root.join("config")).unwrap();
        fs::create_dir_all(root.join("home/Documents")).unwrap();
        fs::write(root.join("config/sietch.toml"), config).unwrap();
        fs::write(root.join("clock"), T.to_string()).unwrap();
        Self {
            root,
            drive: drive.url().to_owned(),
        }
    }

    /// Each run a minute after the last, so `latest` is the newest.
    fn set_clock(&self, minutes: i64) {
        fs::write(self.root.join("clock"), (T + minutes * 60).to_string()).unwrap();
    }

    fn config_file(&self) -> PathBuf {
        self.root.join("config/sietch.toml")
    }

    fn environment(&self, command: &mut Command) {
        command
            .env("HOME", self.root.join("home"))
            .env("SIETCH_CONFIG_DIR", self.root.join("config"))
            .env("SIETCH_HOME", self.root.join("data"))
            .env("XDG_RUNTIME_DIR", self.root.join("run"))
            .env("SIETCH_TEST_CLOCK", self.root.join("clock"))
            .env("SIETCH_TEST_GDRIVE_URL", &self.drive)
            .env("DRIVE_CLIENT_SECRET", CLIENT_SECRET)
            .env("DRIVE_TOKEN", REFRESH_TOKEN);
    }

    fn daemon(&self) -> common::Daemon {
        common::Daemon::start(&self.root.join("run/sietch/sietch.sock"), |command| {
            self.environment(command);
        })
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sietch"));
        self.environment(&mut command);
        command.current_dir(&self.root).args(args);
        command
    }

    fn try_sietch(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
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

    fn sync(&self) {
        let out = self.try_sietch(&["sync", "--json"]);
        assert!(
            out.status.success(),
            "sync had problems: {}",
            String::from_utf8_lossy(&out.stdout)
        );
    }

    fn write(&self, file: &str, contents: impl AsRef<[u8]>) {
        let path = self.root.join("home/Documents").join(file);
        fs::write(path, contents).unwrap();
    }

    fn documents(&self) -> String {
        format!("{}/home/Documents", self.root.display())
    }

    fn password(&self) -> String {
        let out = self.sietch(&["dest", "password", "drive"]);
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    /// `sietch dest sign-in`, with this test as the browser: it opens the
    /// address the command prints, and the fake Drive sends it back.
    fn sign_in(&self) -> String {
        let mut child = self
            .command(&["dest", "sign-in", "drive", "--no-browser"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stderr = BufReader::new(child.stderr.take().unwrap());
        let url = loop {
            let mut line = String::new();
            assert!(
                stderr.read_line(&mut line).unwrap() > 0,
                "no address printed"
            );
            if let Some(url) = line.trim().strip_prefix("http") {
                break format!("http{url}");
            }
        };
        assert!(url.contains("drive.file"), "{url}");
        let browser = ureq::Agent::config_builder()
            .proxy(None)
            .build()
            .new_agent();
        browser.get(&url).call().unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }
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
fn backups_go_to_google_drive() {
    let drive = FakeDrive::start();
    let dir = tempfile::tempdir().unwrap();
    let laptop = Device::new(dir.path().join("laptop"), &config("laptop"), &drive);
    let laptop_daemon = laptop.daemon();

    // The laptop adds a Drive destination; until it signs in, it can't
    // reach it.
    laptop.sietch(&[
        "dest",
        "add",
        "drive",
        "--plugin",
        "gdrive",
        "--client-id",
        CLIENT_ID,
        "--client-secret",
        "env://DRIVE_CLIENT_SECRET",
    ]);
    let listed = laptop.json(&["dest", "ls"]);
    assert_eq!(listed[0]["state"], "unreachable", "{listed:#}");
    assert!(
        listed[0]["problem"].as_str().unwrap().contains("sign-in"),
        "{listed:#}"
    );
    assert_eq!(laptop.sign_in(), REFRESH_TOKEN);
    let text = fs::read_to_string(laptop.config_file()).unwrap();
    assert!(
        !text.contains(REFRESH_TOKEN),
        "sietch doesn't store the token"
    );
    let text = text.replace(
        "client_secret = \"env://DRIVE_CLIENT_SECRET\"",
        "client_secret = \"env://DRIVE_CLIENT_SECRET\"\ntoken = \"env://DRIVE_TOKEN\"",
    );
    fs::write(laptop.config_file(), text).unwrap();
    let listed = laptop.json(&["dest", "ls"]);
    assert_eq!(listed[0]["state"], "empty", "{listed:#}");
    assert_eq!(listed[0]["location"], "gdrive:sietch/laptop");

    // It backs up to its own repository in the Drive folder.
    laptop.sietch(&["dest", "init", "drive"]);
    laptop.write("laptop.txt", "from the laptop");
    laptop.sietch(&["run", "docs", "--wait"]);
    laptop.sync();
    let files = drive.files();
    let has = |path: &str| files.iter().any(|(p, _, trashed)| p == path && !trashed);
    assert!(has("sietch/laptop/config"), "{files:#?}");
    assert!(has("sietch/sietch/laptop/device.pub"), "{files:#?}");

    // A desk pairs with it through the Drive, reads its catalog, and
    // restores its files from there.
    let invite = dir.path().join("desk.invite");
    laptop.sietch(&["invite", "desk", "--out", invite.to_str().unwrap()]);
    let desk = Device::new(dir.path().join("desk"), "# a new computer\n", &drive);
    let desk_daemon = desk.daemon();
    desk.sietch(&["join", invite.to_str().unwrap()]);
    let joined = fs::read_to_string(desk.config_file()).unwrap();
    assert!(joined.contains("plugin = \"gdrive\""), "{joined}");
    desk.sietch(&["dest", "init", "drive"]);
    desk.try_sietch(&["sync"]);
    laptop.sync();
    desk.sync();
    assert_eq!(
        names(&desk.json(&["ls", &laptop.documents(), "--device", "laptop"])),
        ["laptop.txt"]
    );
    let to = dir.path().join("restored");
    desk.sietch(&[
        "restore",
        "latest",
        "--device",
        "laptop",
        "--dest",
        "drive",
        "--to",
        to.to_str().unwrap(),
        "--wait",
    ]);
    let restored = to.join(laptop.documents().trim_start_matches('/'));
    assert_eq!(
        fs::read_to_string(restored.join("laptop.txt")).unwrap(),
        "from the laptop"
    );
    drop(desk_daemon);

    // Cleanup moves what it removes to Drive's trash.
    laptop.set_clock(1);
    laptop.write("second.txt", "a second run");
    laptop.sietch(&["run", "docs", "--wait"]);
    laptop.sietch(&["cleanup", "docs", "--wait"]);
    assert_eq!(laptop.json(&["snapshots"]).as_array().unwrap().len(), 1);
    let trashed: Vec<_> = drive
        .files()
        .into_iter()
        .filter(|(path, _, trashed)| *trashed && path.starts_with("sietch/laptop/snapshots/"))
        .collect();
    assert_eq!(trashed.len(), 1, "{trashed:#?}");

    // Drive's daily limit stops a run, which says so; the next day's run
    // carries on.
    // Bytes that don't compress: xorshift.
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let big: Vec<u8> = (0..3_000_000)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()[0]
        })
        .collect();
    laptop.write("big.bin", &big);
    drive.limit_uploads(Some(500_000));
    laptop.set_clock(2);
    let out = laptop.try_sietch(&["run", "docs", "--wait"]);
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("daily upload limit"), "{said}");
    drive.limit_uploads(None);
    laptop.set_clock(3);
    laptop.sietch(&["run", "docs", "--wait"]);
    let to = dir.path().join("big");
    laptop.sietch(&[
        "restore",
        "latest",
        "--plan",
        "docs",
        "--to",
        to.to_str().unwrap(),
        "--wait",
    ]);
    let restored = to.join(laptop.documents().trim_start_matches('/'));
    assert_eq!(fs::read(restored.join("big.bin")).unwrap(), big);

    // Plain restic reads the repository, copied out of the Drive.
    let password = laptop.password();
    drop(laptop_daemon);
    let copy = dir.path().join("copy");
    drive.copy_to("sietch/laptop", &copy);
    restic_check(&copy, &password);
}

fn restic_check(repo: &Path, password: &str) {
    let out = match Command::new("restic")
        .args(["--no-cache", "--repo"])
        .arg(repo)
        .args(["check", "--read-data"])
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
