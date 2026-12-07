//! M2 end to end: a generated home folder backed up by two plans to two
//! `local` destinations, restored by sietch and by plain restic, and compared
//! byte for byte with what the rules select.
//!
//! This is also the guard every later milestone relies on: repositories stay
//! plain restic repositories (ADR 0005). CI installs restic and sets
//! `SIETCH_REQUIRE_RESTIC`, so there the restic half can't be skipped.
#![cfg(unix)]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

// `usb` names no password: the device derives its own, and `sietch dest
// password` hands it to plain restic.
const CONFIG: &str = r#"[device]
id = "laptop"

[destination.nas]
plugin   = "local"
path     = "~/mnt/nas/sietch"
password = "env://NAS_PASSWORD"

[destination.usb]
plugin   = "local"
path     = "~/mnt/usb/sietch"

[plan.nas-hourly]
destination = "nas"
schedule    = "manual"

[plan.usb-daily]
destination = "usb"
schedule    = "manual"

[[rule]]
name   = "documents"
match  = "glob:~/Documents/**"
action = "include"
to     = ["nas-hourly", "usb-daily"]

[[rule]]
name   = "photos, only to the USB disk"
match  = "glob:~/Photos/**"
action = "include"
to     = ["usb-daily"]

[[rule]]
name   = "dependencies"
match  = "name:node_modules"
action = "exclude"

[[rule]]
name   = "scratch files"
match  = "glob:**/*.tmp"
action = "exclude"

[[rule]]
name   = "a patched dependency"
match  = "glob:~/Documents/site/node_modules/patched/**"
action = "include"

[[rule]]
name      = "disk images only to the USB disk"
match     = "name:*.iso"
to_remove = ["nas-hourly"]
"#;

const PASSWORDS: [(&str, &str); 1] = [("NAS_PASSWORD", "nas pw")];

/// The generated home folder: path below it → contents.
fn home_files() -> BTreeMap<&'static str, Vec<u8>> {
    let noise = |seed: u32, len: u32| -> Vec<u8> {
        (0..len)
            .map(|i| (i.wrapping_add(seed).wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect()
    };
    BTreeMap::from([
        ("Documents/letter.txt", b"Dear family,\n".to_vec()),
        ("Documents/empty", Vec::new()),
        (
            "Documents/[draft] *final*?.md",
            b"names with glob characters".to_vec(),
        ),
        (
            "Documents/Øre & ünïcode/süß.txt",
            "unicode names".as_bytes().to_vec(),
        ),
        ("Documents/taxes/2026/scan.pdf", noise(1, 3_000_000)),
        ("Documents/taxes/notes.tmp", b"scratch".to_vec()),
        ("Documents/site/index.html", b"<h1>hi</h1>".to_vec()),
        (
            "Documents/site/node_modules/left-pad/index.js",
            b"module.exports".to_vec(),
        ),
        (
            "Documents/site/node_modules/patched/index.js",
            b"patched".to_vec(),
        ),
        ("Documents/backup.iso", noise(2, 1_500_000)),
        ("Photos/2026/beach.jpg", noise(3, 2_000_000)),
        ("Photos/2026/beach.jpg.tmp", b"half-written".to_vec()),
        (
            "Downloads/installer.exe",
            b"not selected by any rule".to_vec(),
        ),
    ])
}

/// What each plan should hold, below the home folder.
fn expected(plan: &str) -> Vec<&'static str> {
    let mut files = vec![
        "Documents/[draft] *final*?.md",
        "Documents/empty",
        "Documents/letter.txt",
        "Documents/site/index.html",
        "Documents/site/node_modules/patched/index.js",
        "Documents/taxes/2026/scan.pdf",
        "Documents/Øre & ünïcode/süß.txt",
    ];
    if plan == "usb-daily" {
        files.extend(["Documents/backup.iso", "Photos/2026/beach.jpg"]);
    }
    files.sort_unstable();
    files
}

struct Sandbox(tempfile::TempDir);

impl Sandbox {
    fn home(&self) -> PathBuf {
        self.0.path().join("home")
    }

    fn environment(&self, command: &mut Command) {
        command
            .env("HOME", self.home())
            .env("SIETCH_CONFIG_DIR", self.0.path().join("config"))
            .env("SIETCH_HOME", self.0.path().join("data"))
            .env("XDG_RUNTIME_DIR", self.0.path().join("run"));
    }

    fn daemon(&self) -> common::Daemon {
        common::Daemon::start(&self.0.path().join("run/sietch/sietch.sock"), |command| {
            self.environment(command);
            command.envs(PASSWORDS);
        })
    }

    fn sietch(&self, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sietch"));
        self.environment(&mut command);
        let out = command.args(args).output().unwrap();
        assert!(
            out.status.success(),
            "sietch {args:?} failed:\n{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        out
    }
}

/// Files below `dir`, relative to it, sorted.
fn files_below(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(base, &path, out);
            } else {
                out.push(
                    path.strip_prefix(base)
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .to_owned(),
                );
            }
        }
    }
    let mut out = Vec::new();
    if dir.exists() {
        walk(dir, dir, &mut out);
    }
    out.sort();
    out
}

/// A restored copy of the home folder holds exactly the plan's selection,
/// with the same bytes and modification times.
fn assert_restored(home: &Path, restored_home: &Path, plan: &str, by: &str) {
    assert_eq!(
        files_below(restored_home),
        expected(plan),
        "{plan} restored by {by}"
    );
    for file in expected(plan) {
        let (original, copy) = (home.join(file), restored_home.join(file));
        assert!(
            fs::read(&original).unwrap() == fs::read(&copy).unwrap(),
            "{file} differs in {plan} restored by {by}"
        );
        assert_eq!(
            fs::metadata(&original).unwrap().modified().unwrap(),
            fs::metadata(&copy).unwrap().modified().unwrap(),
            "{file}'s time in {plan} restored by {by}"
        );
    }
}

/// Plain restic, or `None` when it isn't installed and not required.
fn restic(repo: &Path, password: &str, args: &[&str]) -> Option<String> {
    let out = match Command::new("restic")
        .arg("--no-cache")
        .arg("--repo")
        .arg(repo)
        .args(args)
        .env("RESTIC_PASSWORD", password)
        .output()
    {
        Ok(out) => out,
        Err(err) if std::env::var_os("SIETCH_REQUIRE_RESTIC").is_none() => {
            eprintln!("skipping plain restic: {err}");
            return None;
        }
        Err(err) => panic!("restic is required here: {err}"),
    };
    assert!(
        out.status.success(),
        "restic {args:?} failed:\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[test]
fn two_plans_to_two_destinations_restore_exactly_their_selection() {
    let sandbox = Sandbox(tempfile::tempdir().unwrap());
    let home = sandbox.home();
    for (file, contents) in home_files() {
        let path = home.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, contents).unwrap();
    }
    fs::create_dir_all(home.join("mnt/nas")).unwrap();
    fs::create_dir_all(home.join("mnt/usb")).unwrap();
    fs::create_dir_all(sandbox.0.path().join("config")).unwrap();
    fs::write(sandbox.0.path().join("config/sietch.toml"), CONFIG).unwrap();

    let _daemon = sandbox.daemon();
    sandbox.sietch(&["dest", "init", "nas"]);
    sandbox.sietch(&["dest", "init", "usb"]);
    sandbox.sietch(&["run", "nas-hourly", "--wait"]);
    sandbox.sietch(&["run", "usb-daily", "--wait"]);

    let derived = sandbox.sietch(&["dest", "password", "usb"]);
    let derived = String::from_utf8(derived.stdout).unwrap();
    let derived = derived.trim();
    assert_eq!(derived.len(), 64, "{derived}");
    let relative_home = home.strip_prefix("/").unwrap();
    for (plan, dest, password) in [
        ("nas-hourly", "nas", "nas pw"),
        ("usb-daily", "usb", derived),
    ] {
        let to = sandbox.0.path().join(format!("restored-{plan}"));
        sandbox.sietch(&[
            "restore",
            "--wait",
            "latest",
            "--plan",
            plan,
            "--to",
            to.to_str().unwrap(),
        ]);
        assert_restored(&home, &to.join(relative_home), plan, "sietch");

        // Each device's repository is a folder of the destination.
        let repo = home.join("mnt").join(dest).join("sietch/laptop");
        if restic(&repo, password, &["check", "--read-data"]).is_none() {
            continue;
        }
        let to = sandbox.0.path().join(format!("restic-{plan}"));
        let tag = format!("sietch:plan={plan}");
        restic(
            &repo,
            password,
            &[
                "restore",
                "latest",
                "--tag",
                &tag,
                "--target",
                to.to_str().unwrap(),
            ],
        );
        assert_restored(&home, &to.join(relative_home), plan, "restic");
    }
}
