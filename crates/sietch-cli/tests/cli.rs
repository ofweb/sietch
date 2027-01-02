//! The `sietch` binary against a config and home folder in a temporary folder.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Sandbox(PathBuf);

impl Sandbox {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("sietch-cli-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for file in [
            "home/Documents/a.txt",
            "home/Documents/proj/target/x.o",
            "home/Documents/proj/src/main.rs",
            "home/Downloads/z.zip",
        ] {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        }
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(root.join("config/sietch.toml"), CONFIG).unwrap();
        Self(root)
    }

    fn sietch(&self, args: &[&str]) -> Output {
        self.sietch_with(args, &[])
    }

    fn sietch_with(&self, args: &[&str], vars: &[(&str, &str)]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sietch"));
        self.environment(&mut command);
        command
            .args(args)
            .envs(vars.iter().copied())
            .output()
            .unwrap()
    }

    fn environment(&self, command: &mut Command) {
        command
            .env("HOME", self.0.join("home"))
            .env("SIETCH_CONFIG_DIR", self.0.join("config"))
            .env("SIETCH_HOME", self.0.join("data"))
            .env("XDG_RUNTIME_DIR", self.0.join("run"));
    }

    /// Starts the daemon, which reads passwords from `vars`.
    fn daemon(&self, vars: &[(&str, &str)]) -> common::Daemon {
        common::Daemon::start(&self.0.join("run/sietch/sietch.sock"), |command| {
            self.environment(command);
            command.envs(vars.iter().copied());
        })
    }

    fn write_config(&self, text: &str) {
        fs::write(self.0.join("config/sietch.toml"), text).unwrap();
    }

    fn config(&self) -> String {
        fs::read_to_string(self.0.join("config/sietch.toml")).unwrap()
    }

    fn home(&self) -> &Path {
        &self.0
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

const CONFIG: &str = r#"[destination.d]
plugin = "local"
path = "/backups"
password = "env://PASSWORD"

[plan.daily]
destination = "d"
schedule = "daily"

# Broad picks.
[[rule]]
name = "documents"
match = "glob:~/Documents/**"
action = "include"
to = ["daily"]

[[rule]]
name = "build output"
match = "name:target"
action = "exclude"

[[test]]
path = "~/Documents/proj/target/x.o"
expect = "exclude"
"#;

#[test]
fn explain_shows_the_deciding_rule() {
    let sandbox = Sandbox::new("explain");
    let out = sandbox.sietch(&["explain", "~/Documents/proj/target/x.o"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(
        text.contains("Verdict: out, decided by #2 build output"),
        "{text}"
    );
    assert!(text.contains("folder ~/Documents/proj/target"), "{text}");

    let out = sandbox.sietch(&["explain", "--json", "~/Documents/a.txt"]);
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["verdict"], "included");
    assert_eq!(json["plans"][0]["plan"], "daily");
    assert_eq!(json["exists"], true);
}

#[test]
fn preview_walks_the_rule_folders() {
    let sandbox = Sandbox::new("preview");
    let out = sandbox.sietch(&["preview", "--json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["roots"].as_array().unwrap().len(), 1);
    assert_eq!(json["roots"][0]["state"], "partly");
    assert_eq!(json["included"]["files"], 2);
    assert_eq!(json["plans"][0]["files"], 2);

    let out = sandbox.sietch(&["preview", "--plan", "nope"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("there is no plan `nope`; plans: daily"));
}

#[test]
fn rules_test_and_guarded_edits() {
    let sandbox = Sandbox::new("edits");
    let out = sandbox.sietch(&["rules", "test"]);
    assert!(out.status.success(), "{}", stdout(&out));

    // Moving the exclude above the include would let x.o in.
    let out = sandbox.sietch(&["rules", "mv", "build output", "--top"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("would make rule tests fail"),
        "{}",
        stderr(&out)
    );
    assert_eq!(sandbox.config(), CONFIG);

    // Without the test, the move goes through and keeps the comment.
    let without_test = CONFIG.split("[[test]]").next().unwrap();
    fs::write(sandbox.home().join("config/sietch.toml"), without_test).unwrap();
    let out = sandbox.sietch(&["rules", "mv", "2", "1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let config = sandbox.config();
    assert!(
        config.contains("# Broad picks.\n[[rule]]\nname = \"documents\""),
        "{config}"
    );
    let list = stdout(&sandbox.sietch(&["rules", "ls"]));
    assert!(
        list.lines().nth(1).unwrap().contains("build output"),
        "{list}"
    );
}

#[cfg(unix)]
#[test]
fn rule_edits_preserve_managed_configuration_links() {
    let sandbox = Sandbox::new("managed");
    sandbox.write_config("");
    let folder = sandbox.home().join("config/conf.d");
    fs::create_dir_all(&folder).unwrap();
    let source = sandbox.home().join("managed.toml");
    let text = CONFIG.split("[[test]]").next().unwrap();
    fs::write(&source, text).unwrap();
    let link = folder.join("nixos.toml");
    std::os::unix::fs::symlink(&source, &link).unwrap();
    let out = sandbox.sietch(&["rules", "mv", "2", "1"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("read-only"), "{}", stderr(&out));
    assert!(link.is_symlink());
    assert_eq!(fs::read_to_string(source).unwrap(), text);
}

#[test]
fn config_problems_point_at_lines() {
    let sandbox = Sandbox::new("broken");
    let broken = CONFIG.replace("name:target", "re:(");
    fs::write(sandbox.home().join("config/sietch.toml"), broken).unwrap();
    let out = sandbox.sietch(&["rules", "ls"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("sietch.toml:17: rule #2 `build output`: invalid matcher `re:(`"),
        "{}",
        stderr(&out)
    );
}

const DESTINATIONS: &str = r#"[device]
id = "laptop"

[destination.nas]
plugin = "local"
path = "~/nas/sietch"
password = "env://NAS_PASSWORD"

[destination.usb]
plugin = "local"
path = "~/usb/sietch"
password = "env://USB_PASSWORD"
"#;

const PASSWORDS: [(&str, &str); 2] = [("NAS_PASSWORD", "nas pw"), ("USB_PASSWORD", "usb pw")];

fn json(output: &Output) -> serde_json::Value {
    assert!(output.status.success(), "{}", stderr(output));
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn destinations_are_listed_and_initialised_with_shared_chunker_params() {
    let sandbox = Sandbox::new("dest");
    sandbox.write_config(DESTINATIONS);
    let _daemon = sandbox.daemon(&PASSWORDS);
    let home = sandbox.home().join("home");

    // Neither disk is plugged in.
    let listed = json(&sandbox.sietch(&["dest", "ls", "--json"]));
    assert_eq!(listed[0]["name"], "nas");
    assert_eq!(listed[0]["plugin"], "local");
    assert_eq!(listed[0]["settings"]["path"], "~/nas/sietch");
    assert_eq!(listed[0]["state"], "unreachable");
    let out = sandbox.sietch_with(&["dest", "init", "nas"], &PASSWORDS);
    assert!(!out.status.success());
    assert!(
        !home.join("nas/sietch").exists(),
        "made a folder where the disk should be"
    );

    // The NAS is mounted; the USB disk still isn't, so it can't be asked
    // for chunker settings it might already have.
    fs::create_dir(home.join("nas")).unwrap();
    let out = sandbox.sietch_with(&["dest", "init", "nas"], &PASSWORDS);
    assert!(
        stderr(&out).contains("can't reach `usb` to reuse its chunker settings"),
        "{}",
        stderr(&out)
    );
    let nas = json(&sandbox.sietch_with(
        &["dest", "init", "nas", "--json", "--new-chunker-params"],
        &PASSWORDS,
    ));
    assert_eq!(nas["version"], 2);
    assert_eq!(nas["chunker_params_from"], serde_json::Value::Null);

    fs::create_dir(home.join("usb")).unwrap();
    let listed = json(&sandbox.sietch(&["dest", "ls", "--json"]));
    assert_eq!(listed[0]["state"], "ready");
    assert_eq!(listed[1]["state"], "empty");

    let usb = json(&sandbox.sietch_with(&["dest", "init", "usb", "--json"], &PASSWORDS));
    assert_eq!(usb["chunker_params_from"], "nas");
    assert_eq!(usb["chunker_polynomial"], nas["chunker_polynomial"]);

    // Plain restic sees the same: each repository opens with its own
    // password and has the shared polynomial.
    for (name, password) in [("nas", "nas pw"), ("usb", "usb pw")] {
        let restic = Command::new("restic")
            .args(["--no-cache", "--repo"])
            .arg(home.join(name).join("sietch/laptop"))
            .args(["cat", "config"])
            .env("RESTIC_PASSWORD", password)
            .output();
        match restic {
            Ok(out) => {
                let config = json(&out);
                assert_eq!(config["chunker_polynomial"], nas["chunker_polynomial"]);
            }
            Err(err) if std::env::var_os("SIETCH_REQUIRE_RESTIC").is_none() => {
                eprintln!("skipping the plain restic check: {err}");
                break;
            }
            Err(err) => panic!("restic is required here: {err}"),
        }
    }

    let out = sandbox.sietch_with(&["dest", "init", "usb"], &PASSWORDS);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("destination `usb` already holds a repository"),
        "{}",
        stderr(&out)
    );

    let out = sandbox.sietch(&["dest", "ls"]);
    let text = stdout(&out);
    assert!(
        text.contains("nas   local   path=~/nas/sietch  ready"),
        "{text}"
    );
}

#[test]
fn a_missing_password_names_its_reference() {
    let sandbox = Sandbox::new("dest-secret");
    sandbox.write_config(DESTINATIONS);
    let _daemon = sandbox.daemon(&[]);
    fs::create_dir(sandbox.home().join("home/nas")).unwrap();
    fs::create_dir(sandbox.home().join("home/usb")).unwrap();
    let out = sandbox.sietch(&["dest", "init", "nas"]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("can't initialise destination `nas`"), "{err}");
    assert!(err.contains("env://NAS_PASSWORD"), "{err}");
    assert!(
        !sandbox
            .home()
            .join("home/nas/sietch/laptop/config")
            .exists()
    );
}

const RUN_CONFIG: &str = r#"[device]
id = "laptop"

[destination.nas]
plugin = "local"
path = "~/nas/sietch"
password = "env://NAS_PASSWORD"

[plan.docs]
destination = "nas"
schedule = "manual"
retention = { last = 1 }

[[rule]]
name = "documents"
match = "glob:~/Documents/**"
action = "include"
to = ["docs"]

[[rule]]
name = "build output"
match = "name:target"
action = "exclude"

[[rule]]
name = "keep the build notes"
match = "glob:~/Documents/proj/target/NOTES.md"
action = "include"
"#;

/// The job that `--wait --json` follows, from its last line.
fn finished_job(output: &Output) -> serde_json::Value {
    let text = stdout(output);
    let last = text.lines().last().unwrap_or_default();
    let line: serde_json::Value =
        serde_json::from_str(last).unwrap_or_else(|err| panic!("{err}: {text}{}", stderr(output)));
    assert_eq!(line["event"], "finished", "{text}");
    line["job"].clone()
}

/// Paths in the latest snapshot, below `below`, as plain restic lists them;
/// `None` when restic isn't installed (CI requires it).
fn restic_ls(repo: &Path, password: &str, below: &Path) -> Option<Vec<String>> {
    let out = match Command::new("restic")
        .args(["--no-cache", "--repo"])
        .arg(repo)
        .args(["ls", "--json", "latest"])
        .env("RESTIC_PASSWORD", password)
        .output()
    {
        Ok(out) => out,
        Err(err) if std::env::var_os("SIETCH_REQUIRE_RESTIC").is_none() => {
            eprintln!("skipping the plain restic check: {err}");
            return None;
        }
        Err(err) => panic!("restic is required here: {err}"),
    };
    assert!(out.status.success(), "{}", stderr(&out));
    let below = below.to_str().unwrap();
    let mut paths: Vec<String> = stdout(&out)
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter_map(|node| node["path"].as_str().map(str::to_owned))
        .filter_map(|path| path.strip_prefix(below).map(str::to_owned))
        .collect();
    paths.sort();
    Some(paths)
}

#[test]
#[cfg(unix)]
fn an_unsupported_name_marks_the_run_partial_and_the_other_file_can_be_restored() {
    use std::os::unix::ffi::OsStrExt;

    let sandbox = Sandbox::new("invalid-name");
    sandbox.write_config(RUN_CONFIG);
    let home = sandbox.home().join("home");
    fs::create_dir(home.join("nas")).unwrap();
    let docs = home.join("Documents");
    let valid = docs.join("bad-\u{fffd}");
    fs::write(&valid, b"valid").unwrap();
    fs::write(
        docs.join(std::ffi::OsStr::from_bytes(b"bad-\xff")),
        b"invalid",
    )
    .unwrap();
    let _daemon = sandbox.daemon(&[("NAS_PASSWORD", "nas pw")]);
    assert!(sandbox.sietch(&["dest", "init", "nas"]).status.success());
    let out = sandbox.sietch(&["run", "docs", "--wait", "--json"]);
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    let job = finished_job(&out);
    assert_eq!(job["state"], "incomplete");
    assert!(
        job["result"]["unreadable"][0]["error"]
            .as_str()
            .unwrap()
            .contains("UTF-8")
    );
    assert_eq!(
        json(&sandbox.sietch(&["runs", "--json"]))[0]["partial"],
        true
    );
    let to = sandbox.home().join("restored");
    let out = sandbox.sietch(&[
        "restore",
        "latest",
        "--plan",
        "docs",
        "--to",
        to.to_str().unwrap(),
        "--wait",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        fs::read(to.join(valid.strip_prefix("/").unwrap())).unwrap(),
        b"valid"
    );
}

#[test]
fn back_up_list_restore_and_clean_up() {
    let sandbox = Sandbox::new("run");
    sandbox.write_config(RUN_CONFIG);
    let home = sandbox.home().join("home");
    for file in [
        "Documents/proj/target/NOTES.md",
        "Documents/[draft] *final*?.txt",
    ] {
        fs::create_dir_all(home.join(file).parent().unwrap()).unwrap();
        fs::write(home.join(file), file).unwrap();
    }
    fs::create_dir(home.join("nas")).unwrap();
    let password = [("NAS_PASSWORD", "nas pw")];
    let _daemon = sandbox.daemon(&password);
    let out = sandbox.sietch(&["dest", "init", "nas"]);
    assert!(out.status.success(), "{}", stderr(&out));

    let out = sandbox.sietch(&["run", "docs", "--wait", "--json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let job = finished_job(&out);
    assert_eq!(job["state"], "succeeded");
    let first = &job["result"];
    assert_eq!(first["plan"], "docs");
    // a.txt, proj/src/main.rs, NOTES.md and the draft.
    assert_eq!(first["files_new"], 4);
    assert_eq!(first["files_read"], 4);
    assert_eq!(first["paths"][0], home.join("Documents").to_str().unwrap());

    let documents = home.join("Documents");
    if let Some(paths) = restic_ls(&home.join("nas/sietch/laptop"), "nas pw", &documents) {
        assert_eq!(
            paths,
            [
                "",
                "/[draft] *final*?.txt",
                "/a.txt",
                "/proj",
                "/proj/src",
                "/proj/src/main.rs",
                "/proj/target",
                "/proj/target/NOTES.md",
            ]
        );
    }

    // One changed file (a different size, so the change shows within the
    // same second): only it is read.
    fs::write(home.join("Documents/a.txt"), "changed since the last run").unwrap();
    let out = sandbox.sietch(&["run", "docs", "--wait"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(
        text.contains("files: 0 new, 1 changed, 3 unchanged"),
        "{text}"
    );
    assert!(text.contains("read 1 file ("), "{text}");

    let out = sandbox.sietch(&["run", "nope"]);
    assert!(stderr(&out).contains("there is no plan `nope`; plans: docs"));

    let listed = json(&sandbox.sietch_with(&["snapshots", "--json"], &password));
    let listed = listed.as_array().unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0]["plan"], "docs");
    assert_eq!(listed[0]["destination"], "nas");
    assert_eq!(listed[1]["files"], 4);
    let text = stdout(&sandbox.sietch_with(&["snapshots", "--plan", "docs"], &password));
    assert!(
        text.contains(&listed[1]["id"].as_str().unwrap()[..8]),
        "{text}"
    );

    // Restored, the latest snapshot is exactly the selection, byte for byte
    // and with its modification times.
    let to = sandbox.home().join("restored");
    let out = sandbox.sietch_with(
        &[
            "restore",
            "--wait",
            "latest",
            "--plan",
            "docs",
            "--to",
            to.to_str().unwrap(),
        ],
        &password,
    );
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("Restored 4 files"),
        "{}",
        stdout(&out)
    );
    let copy = to.join(documents.strip_prefix("/").unwrap());
    let mut restored = Vec::new();
    collect_files(&copy, &copy, &mut restored);
    assert_eq!(
        restored,
        [
            "[draft] *final*?.txt",
            "a.txt",
            "proj/src/main.rs",
            "proj/target/NOTES.md",
        ]
    );
    for file in &restored {
        let (original, copy) = (documents.join(file), copy.join(file));
        assert_eq!(
            fs::read(&original).unwrap(),
            fs::read(&copy).unwrap(),
            "{file}"
        );
        assert_eq!(
            fs::metadata(&original).unwrap().modified().unwrap(),
            fs::metadata(&copy).unwrap().modified().unwrap(),
            "{file}"
        );
    }

    // Never over existing files.
    let out = sandbox.sietch_with(
        &[
            "restore",
            "--wait",
            "latest",
            "--plan",
            "docs",
            "--to",
            to.to_str().unwrap(),
        ],
        &password,
    );
    assert!(!out.status.success());
    assert!(stderr(&out).contains("isn't empty"), "{}", stderr(&out));

    // Retention keeps the last snapshot only.
    let out = sandbox.sietch(&["cleanup", "docs", "--dry-run", "--wait"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains(
            "Would remove 1 snapshot of plan `docs` in `nas`, keeping 1 snapshot (1 last)"
        ),
        "{}",
        stdout(&out)
    );
    let cleaned = finished_job(&sandbox.sietch(&["cleanup", "docs", "--wait", "--json"]));
    let cleaned = &cleaned["result"];
    assert_eq!(cleaned["removed"][0]["id"], listed[0]["id"]);
    assert_eq!(cleaned["kept"][0]["id"], listed[1]["id"]);
    let left = json(&sandbox.sietch_with(&["snapshots", "--json"], &password));
    assert_eq!(left.as_array().unwrap().len(), 1);
    if let Some(check) = restic_check(&home.join("nas/sietch/laptop"), "nas pw") {
        assert!(check.contains("no errors were found"), "{check}");
    }
}

fn restic_check(repo: &Path, password: &str) -> Option<String> {
    match Command::new("restic")
        .args(["--no-cache", "--repo"])
        .arg(repo)
        .args(["check", "--read-data"])
        .env("RESTIC_PASSWORD", password)
        .output()
    {
        Ok(out) => {
            assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
            Some(stdout(&out))
        }
        Err(err) if std::env::var_os("SIETCH_REQUIRE_RESTIC").is_none() => {
            eprintln!("skipping the plain restic check: {err}");
            None
        }
        Err(err) => panic!("restic is required here: {err}"),
    }
}

/// Files below `dir`, relative to `base`, sorted.
fn collect_files(base: &Path, dir: &Path, out: &mut Vec<String>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_files(base, &path, out);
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
    out.sort();
}

/// `dest add` and `dest rm` edit the config the person wrote: their comments
/// and layout stay, and removing what was added gives back the same text.
#[test]
fn destinations_are_added_and_removed_keeping_comments() {
    let sandbox = Sandbox::new("dest-edit");
    let original = r#"# Where backups go.
[destination.d] # the big disk
plugin = "local"
path = "/backups"
password = "env://PASSWORD"

# What runs when.
[plan.daily]
destination = "d"
schedule = "manual"   # by hand for now
"#;
    sandbox.write_config(original);
    let _daemon = sandbox.daemon(&[]);

    let out = sandbox.sietch(&[
        "dest",
        "add",
        "usb",
        "--path",
        "/mnt/usb",
        "--password",
        "env://USB_PW",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        "Added destination `usb` to sietch.toml; `sietch dest init usb` creates its repository.\n"
    );
    assert_eq!(
        sandbox.config(),
        r#"# Where backups go.
[destination.d] # the big disk
plugin = "local"
path = "/backups"
password = "env://PASSWORD"

[destination.usb]
plugin = "local"
path = "/mnt/usb"
password = "env://USB_PW"

# What runs when.
[plan.daily]
destination = "d"
schedule = "manual"   # by hand for now
"#
    );

    let out = sandbox.sietch(&["dest", "ls", "--json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let names: Vec<_> = json(&out)
        .as_array()
        .unwrap()
        .iter()
        .map(|dest| dest["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["d", "usb"]);

    let before = sandbox.config();
    let out = sandbox.sietch(&[
        "dest",
        "add",
        "usb",
        "--path",
        "/elsewhere",
        "--password",
        "env://X",
    ]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("destination `usb` already exists; nothing changed"),
        "{}",
        stderr(&out)
    );
    assert_eq!(sandbox.config(), before);

    let out = sandbox.sietch(&["dest", "rm", "d"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("destination `d` is used by plan `daily`; change or remove it first"),
        "{}",
        stderr(&out)
    );
    assert_eq!(sandbox.config(), before);

    let out = sandbox.sietch(&["dest", "rm", "usb"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        "Removed destination `usb` from sietch.toml; its repository is still there.\n"
    );
    assert_eq!(sandbox.config(), original);

    let out = sandbox.sietch(&["dest", "rm", "usb"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("usb"), "{}", stderr(&out));
}

/// Bytes that neither compress nor deduplicate, so they take real work to
/// back up.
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

const MIB: u64 = 1024 * 1024;

/// A backup cancelled half way leaves a valid repository, and the next run
/// backs up everything.
#[test]
fn a_cancelled_backup_leaves_a_valid_repository() {
    const FILES: u64 = 80;
    let sandbox = Sandbox::new("cancel");
    sandbox.write_config(
        r#"[device]
id = "laptop"

[destination.nas]
plugin = "local"
path = "~/nas/sietch"
password = "env://NAS_PASSWORD"

[plan.docs]
destination = "nas"
schedule = "manual"

[[rule]]
name = "big files"
match = "glob:~/big/**"
action = "include"
to = ["docs"]
"#,
    );
    for file in 0..FILES {
        let path = sandbox.home().join(format!("home/big/{file:02}.bin"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, noise(file, 2 * MIB as usize)).unwrap();
    }
    fs::create_dir_all(sandbox.home().join("home/nas")).unwrap();
    // Leave room for buffered reads before the first pack reaches disk.
    let limit = (16 * MIB).to_string();
    let vars = [
        ("NAS_PASSWORD", "nas-secret"),
        ("SIETCH_TEST_READ_LIMIT", limit.as_str()),
    ];
    let _daemon = sandbox.daemon(&vars);
    let out = sandbox.sietch(&["dest", "init", "nas"]);
    assert!(out.status.success(), "{}", stderr(&out));

    let mut run = Command::new(env!("CARGO_BIN_EXE_sietch"));
    sandbox.environment(&mut run);
    let mut run = run
        .args(["run", "docs", "--wait", "--json"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = std::io::BufRead::lines(std::io::BufReader::new(run.stdout.take().unwrap()));
    let repo = sandbox.home().join("home/nas/sietch/laptop");
    let files_in = |dir: &str| {
        let mut found = Vec::new();
        if repo.join(dir).exists() {
            collect_files(&repo, &repo.join(dir), &mut found);
        }
        found.len()
    };
    let mut job = None;
    let mut packs_when_cancelled = None;
    let mut last = serde_json::Value::Null;
    for line in lines.by_ref() {
        last = serde_json::from_str(&line.unwrap()).unwrap();
        match last["event"].as_str() {
            Some("queued") => job = Some(last["job"].to_string()),
            Some("progress") if packs_when_cancelled.is_none() => {
                let packs = files_in("data");
                if packs == 0 {
                    continue;
                }
                packs_when_cancelled = Some(packs);
                let out = sandbox.sietch(&["queue", "cancel", job.as_deref().unwrap()]);
                assert!(out.status.success(), "{}", stderr(&out));
                assert!(
                    stdout(&out).contains("run plan `docs`  stopping"),
                    "{}",
                    stdout(&out)
                );
            }
            _ => {}
        }
    }
    assert!(!run.wait().unwrap().success());
    assert_eq!(last["event"], "finished");
    assert_eq!(last["job"]["state"], "cancelled", "{last}");
    // It stopped half way: some data written, no snapshot.
    assert!(packs_when_cancelled >= Some(1), "{packs_when_cancelled:?}");
    assert_eq!(files_in("snapshots"), 0);
    if let Some(check) = restic_check(&repo, "nas-secret") {
        assert!(check.contains("no errors were found"), "{check}");
    }

    let out = sandbox.sietch(&["run", "docs", "--wait", "--json"]);
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    let job = finished_job(&out);
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(job["result"]["files_new"], FILES, "{job}");
    assert_eq!(files_in("snapshots"), 1);
    if let Some(check) = restic_check(&repo, "nas-secret") {
        assert!(check.contains("no errors were found"), "{check}");
    }
}

#[test]
fn config_saves_are_guarded_by_tests_kept_and_undone() {
    let sandbox = Sandbox::new("history");
    let _daemon = sandbox.daemon(&[]);

    // Without the exclude rule, the test that pins x.o out would fail.
    let without = CONFIG.replace(
        "[[rule]]\nname = \"build output\"\nmatch = \"name:target\"\naction = \"exclude\"\n\n",
        "",
    );
    assert_ne!(without, CONFIG);
    let out = sandbox.sietch(&["config", "set", "sietch.toml", "--text", &without]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("rule tests fail") && stderr(&out).contains("x.o"),
        "{}",
        stderr(&out)
    );
    assert_eq!(sandbox.config(), CONFIG);

    let renamed = CONFIG.replace("name = \"documents\"", "name = \"papers\"");
    let out = sandbox.sietch(&[
        "config",
        "set",
        "sietch.toml",
        "--text",
        &renamed,
        "-m",
        "Renamed a rule",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "Saved sietch.toml as change #1.\n");
    assert_eq!(sandbox.config(), renamed);

    let out = sandbox.sietch(&["config", "set", "sietch.toml", "--text", &renamed]);
    assert!(stderr(&out).contains("nothing to save"), "{}", stderr(&out));

    // Changes the daemon makes itself are kept too.
    let out = sandbox.sietch(&["dest", "add", "usb", "--path", "/mnt/usb"]);
    assert!(out.status.success(), "{}", stderr(&out));

    let history = json(&sandbox.sietch(&["config", "history", "--json"]));
    let summaries: Vec<&str> = history
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["summary"].as_str().unwrap())
        .collect();
    assert_eq!(summaries, ["Added destination `usb`", "Renamed a rule"]);
    assert_eq!(history[1]["files"][0], "sietch.toml");

    // Undo goes back to before #1, which also undoes #2.
    let out = sandbox.sietch(&["config", "revert", "1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        "Went back to before #1 (Renamed a rule) (change #3).\n"
    );
    assert_eq!(sandbox.config(), CONFIG);
    let table = stdout(&sandbox.sietch(&["config", "history"]));
    assert!(table.contains("Went back to before #1"), "{table}");
    // ... and that can be undone in turn.
    assert!(sandbox.sietch(&["config", "revert", "3"]).status.success());
    assert!(sandbox.config().contains("[destination.usb]"));
    assert!(stderr(&sandbox.sietch(&["config", "revert", "9"])).contains("no change #9"));
}
