//! M7 end to end: getting things back. Two simulated computers pair through
//! a shared destination folder; the desk changes its files over three runs
//! and stops. From the laptop alone, every version of the desk's file is
//! restored and matches what the desk had at that run; two runs of a
//! folder are compared; a folder is dumped as a zip; a version is restored
//! in place; and the web UI's download sends the same bytes.
#![cfg(unix)]

mod common;

use std::fs;
use std::io::Read as _;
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
[plan.docs]
destination = "nas"
schedule    = "manual"

[[rule]]
name   = "documents"
match  = "glob:~/Documents/**"
action = "include"
to     = ["docs"]
"#;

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
            "sync had problems: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn documents(&self) -> String {
        format!("{}/Documents", self.home().display())
    }

    fn document(&self, name: &str) -> PathBuf {
        self.home().join("Documents").join(name)
    }
}

fn paths(differences: &Value, which: &str) -> Vec<String> {
    differences
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["difference"] == which)
        .map(|d| {
            d["path"]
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
fn everything_of_another_device_comes_back() {
    let dir = tempfile::tempdir().unwrap();
    let nas = dir.path().join("nas");
    fs::create_dir_all(&nas).unwrap();

    // The laptop and the desk pair.
    let laptop = Device::new(dir.path().join("laptop"), &laptop_config(&nas));
    let laptop_daemon = laptop.daemon();
    laptop.sietch(&["dest", "init", "nas"]);
    laptop.sietch(&["invite", "desk", "--out", "invite.toml"]);
    let invite = laptop.root.join("invite.toml");
    let desk = Device::new(dir.path().join("desk"), "# a new computer\n");
    let desk_daemon = desk.daemon();
    desk.sietch(&["join", invite.to_str().unwrap()]);
    let config = fs::read_to_string(desk.root.join("config/sietch.toml")).unwrap();
    fs::write(desk.root.join("config/sietch.toml"), config + DESK_PLANS).unwrap();
    desk.sietch(&["dest", "init", "nas"]);

    // Three runs: the report changes each time; a note goes, a list comes.
    let versions = [
        "the report, first draft",
        "the report, second draft, longer than the first",
        "the report, final",
    ];
    fs::write(desk.document("note.txt"), "a note").unwrap();
    fs::create_dir_all(desk.document("old")).unwrap();
    fs::write(desk.document("old/kept.txt"), "unchanged throughout").unwrap();
    for (i, version) in versions.iter().enumerate() {
        desk.set_clock(T + 3600 * i as i64);
        fs::write(desk.document("report.txt"), version).unwrap();
        if i == 1 {
            fs::remove_file(desk.document("note.txt")).unwrap();
            fs::write(desk.document("list.txt"), "milk, eggs").unwrap();
        }
        desk.sietch(&["run", "docs", "--wait"]);
    }
    // The desk gives the laptop a key once it has paired, and the laptop
    // reads the desk's records.
    laptop.sync();
    desk.sync();
    laptop.sync();

    // The desk is off from now on.
    drop(desk_daemon);

    let runs = laptop.json(&["runs", "--device", "desk"]);
    let runs = runs.as_array().unwrap();
    let numbers: Vec<u64> = runs.iter().map(|r| r["run"].as_u64().unwrap()).collect();
    assert_eq!(numbers, [3, 2, 1], "newest first");

    // Every version of the report, restored from the laptop, is what the
    // desk had at that run.
    let report = desk.document("report.txt");
    let history = laptop.json(&["history", report.to_str().unwrap(), "--device", "desk"]);
    let history = history.as_array().unwrap();
    assert_eq!(history.len(), 3, "{history:#?}");
    for (i, version) in history.iter().enumerate() {
        assert_eq!(version["since_run"], i as u64 + 1);
        let to = dir.path().join(format!("version-{i}"));
        laptop.sietch(&[
            "restore",
            version["snapshot"].as_str().unwrap(),
            report.to_str().unwrap(),
            "--device",
            "desk",
            "--dest",
            version["destination"].as_str().unwrap(),
            "--to",
            to.to_str().unwrap(),
            "--wait",
        ]);
        let restored = to.join(report.strip_prefix("/").unwrap());
        assert_eq!(
            fs::read_to_string(&restored).unwrap(),
            versions[i],
            "run {}",
            i + 1
        );
    }

    // Browsing the first run shows what it held.
    let first = laptop.json(&["ls", &desk.documents(), "--device", "desk", "--run", "1"]);
    let names: Vec<&str> = first
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["path"].as_str().unwrap().rsplit('/').next().unwrap())
        .collect();
    assert_eq!(names, ["note.txt", "old", "report.txt"]);

    // Comparing the first and last runs lists exactly what was added,
    // removed and changed; the unchanged file and its folder aren't there.
    let compared = laptop.json(&[
        "compare",
        &desk.documents(),
        "--from",
        "1",
        "--to",
        "3",
        "--device",
        "desk",
    ]);
    let differences = &compared["differences"];
    assert_eq!(paths(differences, "added"), ["list.txt"], "{compared:#}");
    assert_eq!(paths(differences, "removed"), ["note.txt"], "{compared:#}");
    assert_eq!(
        paths(differences, "changed"),
        ["report.txt"],
        "{compared:#}"
    );
    assert_eq!(differences.as_array().unwrap().len(), 3, "{compared:#}");
    let out = laptop.try_sietch(&[
        "compare", "/", "--from", "1", "--to", "9", "--device", "desk",
    ]);
    assert!(!out.status.success());

    // The latest run's folder, as a zip.
    let latest = runs[0]["snapshot"].as_str().unwrap();
    let zip_path = dir.path().join("documents.zip");
    let dumped = laptop.json(&[
        "dump",
        latest,
        &desk.documents(),
        "-o",
        zip_path.to_str().unwrap(),
        "--device",
        "desk",
    ]);
    assert_eq!(dumped["format"], "zip");
    assert_eq!(dumped["files"], 3, "{dumped:#}");
    let mut zip = zip::ZipArchive::new(fs::File::open(&zip_path).unwrap()).unwrap();
    let mut contents = std::collections::BTreeMap::new();
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).unwrap();
        if file.is_file() {
            let mut text = String::new();
            file.read_to_string(&mut text).unwrap();
            contents.insert(file.name().unwrap().into_owned(), text);
        }
    }
    assert_eq!(
        contents.into_iter().collect::<Vec<_>>(),
        [
            ("Documents/list.txt".to_owned(), "milk, eggs".to_owned()),
            (
                "Documents/old/kept.txt".to_owned(),
                "unchanged throughout".to_owned()
            ),
            ("Documents/report.txt".to_owned(), versions[2].to_owned()),
        ]
    );
    // One file, as it is.
    let one = dir.path().join("report-1.txt");
    laptop.sietch(&[
        "dump",
        history[0]["snapshot"].as_str().unwrap(),
        report.to_str().unwrap(),
        "-o",
        one.to_str().unwrap(),
        "--device",
        "desk",
    ]);
    assert_eq!(fs::read_to_string(&one).unwrap(), versions[0]);
    // A dump that fails leaves no file behind.
    let none = dir.path().join("none.zip");
    let out = laptop.try_sietch(&[
        "dump",
        latest,
        "/not/there",
        "-o",
        none.to_str().unwrap(),
        "--device",
        "desk",
    ]);
    assert!(!out.status.success());
    assert!(!none.exists());
    assert_eq!(
        fs::read_dir(dir.path())
            .unwrap()
            .filter(|e| e
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains("partial"))
            .count(),
        0
    );

    // In place: the report goes back to its first draft where it is, over
    // what's there; without --yes and a terminal, nothing happens.
    fs::write(&report, "scribbled over").unwrap();
    let first_snapshot = history[0]["snapshot"].as_str().unwrap();
    let out = laptop.try_sietch(&[
        "restore",
        first_snapshot,
        report.to_str().unwrap(),
        "--device",
        "desk",
        "--dest",
        "nas",
        "--in-place",
        "--wait",
    ]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("--yes"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(fs::read_to_string(&report).unwrap(), "scribbled over");
    laptop.sietch(&[
        "restore",
        first_snapshot,
        report.to_str().unwrap(),
        "--device",
        "desk",
        "--dest",
        "nas",
        "--in-place",
        "--yes",
        "--wait",
    ]);
    assert_eq!(fs::read_to_string(&report).unwrap(), versions[0]);
    assert_eq!(
        fs::read_to_string(desk.document("list.txt")).unwrap(),
        "milk, eggs",
        "nothing else is touched"
    );

    // The web UI downloads the same: signed in, a file as it is and a
    // folder as a zip; not signed in, or from another site, nothing.
    let link = String::from_utf8(laptop.sietch(&["ui", "--no-browser"]).stdout).unwrap();
    let link = link.trim();
    let base = link.split("/login").next().unwrap().to_owned();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into();
    let login = agent.get(link).call().unwrap();
    let cookie = login
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let download = |query: &str, cookie: Option<&str>, site: &str| {
        let mut request = agent
            .get(format!("{base}/api/download?{query}"))
            .header("sec-fetch-site", site);
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
        }
        let mut response = request.call().unwrap();
        let status = response.status().as_u16();
        let disposition = response
            .headers()
            .get("content-disposition")
            .map(|v| v.to_str().unwrap().to_owned())
            .unwrap_or_default();
        let body = response.body_mut().read_to_vec().unwrap();
        (status, disposition, body)
    };
    let encode = |text: &str| -> String {
        text.bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect()
    };
    let file_query = format!(
        "snapshot={}&path={}&device=desk&destination=nas",
        history[1]["snapshot"].as_str().unwrap(),
        encode(report.to_str().unwrap())
    );
    let (status, disposition, body) = download(&file_query, Some(&cookie), "same-origin");
    assert_eq!(status, 200);
    assert!(disposition.contains("report.txt"), "{disposition}");
    assert_eq!(String::from_utf8(body).unwrap(), versions[1]);
    let folder_query = format!(
        "snapshot={latest}&path={}&device=desk",
        encode(&desk.documents())
    );
    let (status, disposition, body) = download(&folder_query, Some(&cookie), "none");
    assert_eq!(status, 200);
    assert!(disposition.contains("Documents.zip"), "{disposition}");
    assert_eq!(body, fs::read(&zip_path).unwrap(), "the same zip as `dump`");
    assert_eq!(download(&file_query, None, "same-origin").0, 401);
    assert_eq!(download(&file_query, Some(&cookie), "cross-site").0, 403);
    let missing = format!("snapshot={latest}&path=/not/there&device=desk");
    let (status, _, body) = download(&missing, Some(&cookie), "same-origin");
    assert_eq!(status, 422);
    assert!(String::from_utf8_lossy(&body).contains("/not/there"));
    drop(laptop_daemon);
}
