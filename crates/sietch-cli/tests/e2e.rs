//! M2 end to end: a generated home folder backed up by two plans to two
//! `local` destinations, restored by sietch and by plain restic, and compared
//! byte for byte with what the rules select: contents, modification times
//! and permission bits of files, symlinks kept as symlinks (never followed),
//! and empty folders.
//!
//! This is also the guard every later milestone relies on: repositories stay
//! plain restic repositories (ADR 0005). CI installs restic and sets
//! `SIETCH_REQUIRE_RESTIC`, so there the restic half can't be skipped.
#![cfg(unix)]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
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
            "Documents/site/build.sh",
            b"#!/bin/sh\necho built\n".to_vec(),
        ),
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

/// Permission bits set on generated files and folders; the rest keep the
/// umask's.
const MODES: [(&str, u32); 4] = [
    ("Documents/site/build.sh", 0o755),
    ("Documents/taxes/2026/scan.pdf", 0o600),
    ("Documents/letter.txt", 0o444),
    ("Documents/sealed", 0o700),
];

/// Symlinks in the generated home folder: path → target. Each must come
/// back as the same link, not as what it points to: one to a file, one to
/// a folder, one leaving the selection and one pointing nowhere.
const SYMLINKS: [(&str, &str); 5] = [
    ("Documents/latest letter", "letter.txt"),
    ("Documents/website", "site"),
    ("Documents/installer", "../Downloads/installer.exe"),
    ("Documents/gone", "no such file"),
    ("Photos/newest", "2026/beach.jpg"),
];

/// Empty folders in the generated home folder.
const EMPTY_FOLDERS: [&str; 3] = ["Documents/new project", "Documents/sealed", "Photos/2027"];

/// Builds the generated home folder.
fn make_home(home: &Path) {
    for (file, contents) in home_files() {
        let path = home.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, contents).unwrap();
    }
    for folder in EMPTY_FOLDERS {
        fs::create_dir_all(home.join(folder)).unwrap();
    }
    for (link, target) in SYMLINKS {
        std::os::unix::fs::symlink(target, home.join(link)).unwrap();
    }
    for (path, mode) in MODES {
        fs::set_permissions(home.join(path), fs::Permissions::from_mode(mode)).unwrap();
    }
}

/// What each plan should hold, below the home folder: files, symlinks, and
/// empty folders with a trailing `/`.
fn expected(plan: &str) -> Vec<String> {
    let mut entries = vec![
        "Documents/[draft] *final*?.md",
        "Documents/empty",
        "Documents/gone",
        "Documents/installer",
        "Documents/latest letter",
        "Documents/letter.txt",
        "Documents/new project/",
        "Documents/sealed/",
        "Documents/site/build.sh",
        "Documents/site/index.html",
        "Documents/site/node_modules/patched/index.js",
        "Documents/taxes/2026/scan.pdf",
        "Documents/website",
        "Documents/Øre & ünïcode/süß.txt",
    ];
    if plan == "usb-daily" {
        entries.extend([
            "Documents/backup.iso",
            "Photos/2026/beach.jpg",
            "Photos/2027/",
            "Photos/newest",
        ]);
    }
    let mut entries: Vec<String> = entries.into_iter().map(str::to_owned).collect();
    entries.sort_unstable();
    entries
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

/// Files, symlinks and empty folders (with a trailing `/`) below `dir`,
/// relative to it, sorted. Symlinks aren't followed.
fn files_below(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        let mut empty = true;
        for entry in fs::read_dir(dir).unwrap() {
            empty = false;
            let path = entry.unwrap().path();
            if fs::symlink_metadata(&path).unwrap().is_dir() {
                walk(base, &path, out);
            } else {
                out.push(relative(base, &path));
            }
        }
        if empty && dir != base {
            out.push(format!("{}/", relative(base, dir)));
        }
    }
    fn relative(base: &Path, path: &Path) -> String {
        path.strip_prefix(base)
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned()
    }
    let mut out = Vec::new();
    if dir.exists() {
        walk(dir, dir, &mut out);
    }
    out.sort();
    out
}

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777
}

/// A restored copy of the home folder holds exactly the plan's selection:
/// files with the same bytes, modification times and permission bits,
/// symlinks with the same targets, and empty folders with the same bits.
fn assert_restored(home: &Path, restored_home: &Path, plan: &str, by: &str) {
    assert_eq!(
        files_below(restored_home),
        expected(plan),
        "{plan} restored by {by}"
    );
    for entry in expected(plan) {
        let (original, copy) = (home.join(&entry), restored_home.join(&entry));
        let kind = fs::symlink_metadata(&copy).unwrap().file_type();
        if fs::symlink_metadata(&original).unwrap().is_symlink() {
            assert!(
                kind.is_symlink(),
                "{entry} isn't a symlink in {plan} restored by {by}"
            );
            assert_eq!(
                fs::read_link(&original).unwrap(),
                fs::read_link(&copy).unwrap(),
                "{entry}'s target in {plan} restored by {by}"
            );
            continue;
        }
        assert_eq!(
            mode(&original),
            mode(&copy),
            "{entry}'s mode in {plan} restored by {by}"
        );
        if entry.ends_with('/') {
            assert!(
                kind.is_dir(),
                "{entry} isn't a folder in {plan} restored by {by}"
            );
            continue;
        }
        assert!(
            kind.is_file(),
            "{entry} isn't a file in {plan} restored by {by}"
        );
        assert!(
            fs::read(&original).unwrap() == fs::read(&copy).unwrap(),
            "{entry} differs in {plan} restored by {by}"
        );
        assert_eq!(
            fs::metadata(&original).unwrap().modified().unwrap(),
            fs::metadata(&copy).unwrap().modified().unwrap(),
            "{entry}'s time in {plan} restored by {by}"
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
    make_home(&home);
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
