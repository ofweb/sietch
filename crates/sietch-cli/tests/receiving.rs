//! M8 end to end: receiving. The laptop keeps copies of the desk's
//! pictures, from the desk's backups, while the desk is off. They follow
//! the desk's changes, deletions and new pictures; a file of the laptop's
//! own in the way is left alone and reported, and so is a copy changed
//! here; the laptop's own backups skip the copies; `copy` takes one folder
//! once; and stopping the receive deletes the copies, and only them.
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

const DESK_PLANS: &str = r#"
[plan.photos]
destination = "nas"
schedule    = "manual"

[[rule]]
name   = "pictures"
match  = "glob:~/Pictures/**"
action = "include"
to     = ["photos"]
"#;

struct Device {
    root: PathBuf,
}

impl Device {
    fn new(root: PathBuf, config: &str) -> Self {
        fs::create_dir_all(root.join("config")).unwrap();
        fs::create_dir_all(root.join("home/Documents")).unwrap();
        fs::create_dir_all(root.join("home/Pictures/trip")).unwrap();
        fs::write(root.join("config/sietch.toml"), config).unwrap();
        fs::write(root.join("clock"), T.to_string()).unwrap();
        Self { root }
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

    /// Reads and writes records; a device's key may not be there yet, so
    /// problems don't fail it.
    fn sync(&self) {
        self.try_sietch(&["sync", "--json"]);
    }

    fn picture(&self, name: &str) -> PathBuf {
        self.home().join("Pictures").join(name)
    }

    fn pictures(&self) -> String {
        format!("{}/Pictures", self.home().display())
    }
}

/// The files below `folder`, relative to it, with their contents.
fn files(folder: &Path) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut stack = vec![folder.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                found.push((
                    path.strip_prefix(folder)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    fs::read_to_string(&path).unwrap(),
                ));
            }
        }
    }
    found.sort();
    found
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect()
}

fn read_only(path: &Path) -> bool {
    fs::metadata(path).unwrap().permissions().mode() & 0o222 == 0
}

/// What the inbox says the receive left alone: each file's name and why.
fn in_the_way(device: &Device) -> Vec<(String, String)> {
    let inbox = device.json(&["inbox"]);
    let item = inbox["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["kind"] == "receive_in_the_way")
        .unwrap_or_else(|| panic!("{inbox:#}"));
    let mut reported: Vec<(String, String)> = item["in_the_way"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            let path = entry["path"].as_str().unwrap();
            (
                path.rsplit('/').next().unwrap().to_owned(),
                entry["why"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    reported.sort();
    reported
}

#[test]
fn copies_of_another_device_follow_it_while_it_is_off() {
    let dir = tempfile::tempdir().unwrap();
    let nas = dir.path().join("nas");
    fs::create_dir_all(&nas).unwrap();

    // The laptop and the desk pair; the desk backs up its pictures.
    let laptop = Device::new(dir.path().join("laptop"), &laptop_config(&nas));
    let _laptop_daemon = laptop.daemon();
    laptop.sietch(&["dest", "init", "nas"]);
    laptop.sietch(&["invite", "desk", "--out", "invite.toml"]);
    let invite = laptop.root.join("invite.toml");
    let desk = Device::new(dir.path().join("desk"), "# a new computer\n");
    let desk_daemon = desk.daemon();
    desk.sietch(&["join", invite.to_str().unwrap()]);
    let config = fs::read_to_string(desk.root.join("config/sietch.toml")).unwrap();
    fs::write(desk.root.join("config/sietch.toml"), config + DESK_PLANS).unwrap();
    desk.sietch(&["dest", "init", "nas"]);
    fs::write(desk.picture("a.jpg"), "a, first").unwrap();
    fs::write(desk.picture("b.jpg"), "b").unwrap();
    fs::write(desk.picture("trip/c.jpg"), "c").unwrap();
    desk.sietch(&["run", "photos", "--wait"]);
    laptop.sync();
    desk.sync();
    laptop.sync();
    drop(desk_daemon);

    // A receive that isn't one is refused.
    let out = laptop.try_sietch(&["receive", "add", "phone:/home/x/Pictures", "~/x"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("isn't a device this one is paired with"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // The laptop receives the desk's pictures into its documents, with the
    // desk off.
    let into = laptop.home().join("Documents/From desk");
    let existing = into.join(".sietch-receiving");
    fs::create_dir_all(&existing).unwrap();
    fs::write(existing.join("mine.txt"), "mine").unwrap();
    let source = format!("desk:{}", desk.pictures());
    laptop.sietch(&[
        "receive",
        "add",
        &source,
        "~/Documents/From desk",
        "--name",
        "photos",
    ]);
    laptop.sietch(&["receive", "run", "photos", "--wait"]);
    assert_eq!(
        fs::read_to_string(existing.join("mine.txt")).unwrap(),
        "mine"
    );
    fs::remove_file(existing.join("mine.txt")).unwrap();
    fs::remove_dir(existing).unwrap();
    assert_eq!(
        files(&into),
        pairs(&[("a.jpg", "a, first"), ("b.jpg", "b"), ("trip/c.jpg", "c")])
    );
    assert!(read_only(&into.join("a.jpg")));
    let listed = laptop.json(&["receive", "ls"]);
    let photos = &listed["receives"][0];
    assert_eq!(photos["name"], "photos", "{listed:#}");
    assert_eq!(photos["copies"], 3, "{listed:#}");
    assert_eq!(photos["folder"], desk.pictures().as_str());

    // The laptop's own backup skips the copies: the desk backs them up.
    fs::write(laptop.home().join("Documents/mine.txt"), "mine").unwrap();
    laptop.sietch(&["run", "docs", "--wait"]);
    let own = laptop.json(&["ls", laptop.home().join("Documents").to_str().unwrap()]);
    let names: Vec<&str> = own
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["path"].as_str().unwrap().rsplit('/').next().unwrap())
        .collect();
    assert_eq!(names, ["mine.txt"], "{own:#}");

    // A copy changed here stops being a copy: it is left alone, reported,
    // and backed up as the laptop's own. No new run of the desk's is known
    // yet, so only this run looks at it.
    let c = into.join("trip/c.jpg");
    fs::set_permissions(&c, fs::Permissions::from_mode(0o644)).unwrap();
    // Keep size and mtime identical to the restored copy.
    let modified = fs::metadata(&c).unwrap().modified().unwrap();
    fs::write(&c, "X").unwrap();
    fs::File::options()
        .write(true)
        .open(&c)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    laptop.sietch(&["run", "docs", "--wait"]);
    let trip = laptop.json(&["ls", into.join("trip").to_str().unwrap()]);
    assert_eq!(trip.as_array().unwrap().len(), 1, "{trip:#}");
    laptop.sietch(&["receive", "run", "photos", "--wait"]);
    assert_eq!(in_the_way(&laptop), pairs(&[("c.jpg", "changed")]));

    // The desk changes a picture, deletes one and adds one. Here, a file of
    // the laptop's own is where the new one would go.
    let desk_daemon = desk.daemon();
    fs::write(desk.root.join("clock"), (T + 3600).to_string()).unwrap();
    fs::write(desk.picture("a.jpg"), "a, second and longer").unwrap();
    fs::remove_file(desk.picture("b.jpg")).unwrap();
    fs::write(desk.picture("d.jpg"), "d").unwrap();
    desk.sietch(&["run", "photos", "--wait"]);
    desk.sync();
    drop(desk_daemon);
    fs::write(into.join("d.jpg"), "the laptop's own d").unwrap();
    laptop.sync();
    laptop.sietch(&["receive", "run", "photos", "--wait"]);
    assert_eq!(
        files(&into),
        pairs(&[
            ("a.jpg", "a, second and longer"),
            ("d.jpg", "the laptop's own d"),
            ("trip/c.jpg", "X"),
        ])
    );
    assert_eq!(
        in_the_way(&laptop),
        pairs(&[("c.jpg", "not_ours"), ("d.jpg", "not_ours")])
    );

    // A folder, once, under its own name.
    let downloads = laptop.home().join("Downloads");
    let trip = format!("desk:{}/trip", desk.pictures());
    laptop.sietch(&["copy", &trip, "~/Downloads", "--wait"]);
    assert_eq!(files(&downloads), pairs(&[("trip/c.jpg", "c")]));
    let out = laptop.try_sietch(&["copy", &trip, "~/Downloads", "--wait"]);
    assert!(!out.status.success(), "a copy doesn't write over one");

    // Stopping the receive deletes its copies, and only them.
    // The daemon queues that itself, once the rule is gone.
    laptop.sietch(&["receive", "rm", "photos"]);
    let left = pairs(&[("d.jpg", "the laptop's own d"), ("trip/c.jpg", "X")]);
    let started = std::time::Instant::now();
    while files(&into) != left {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(30),
            "the copies weren't removed: {:?}",
            files(&into)
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let listed = laptop.json(&["receive", "ls"]);
    assert_eq!(listed["receives"], Value::Array(vec![]), "{listed:#}");
    let inbox = laptop.json(&["inbox"]);
    assert!(
        !inbox["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["kind"] == "receive_in_the_way"),
        "{inbox:#}"
    );
}
