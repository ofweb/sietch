//! End-to-end tests for B-0003: embedded Google Drive guide, `dest set`,
//! daemon-backed `dest sign-in` (`--raw` and `--save`), strong password
//! generator, exact-match verification, recovery summary, and `join --inspect`.
#![cfg(unix)]

mod common;

use std::fs;
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::Daemon;
use sietch_repo::fake_gdrive::{CLIENT_ID, CLIENT_SECRET, FakeDrive, REFRESH_TOKEN};

struct Sandbox(tempfile::TempDir);

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("home")).unwrap();
        fs::create_dir_all(dir.path().join("config")).unwrap();
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::create_dir_all(dir.path().join("run")).unwrap();
        Self(dir)
    }

    fn root(&self) -> &Path {
        self.0.path()
    }

    fn socket(&self) -> PathBuf {
        self.root().join("run/sietch/sietch.sock")
    }

    fn environment(&self, cmd: &mut Command) {
        cmd.env("HOME", self.root().join("home"))
            .env("SIETCH_CONFIG_DIR", self.root().join("config"))
            .env("SIETCH_HOME", self.root().join("data"))
            .env("XDG_RUNTIME_DIR", self.root().join("run"))
            .env("SIETCH_UI_LISTEN", "127.0.0.1:0");
    }

    fn daemon(&self, extra: &[(&str, &str)]) -> Daemon {
        Daemon::start(&self.socket(), |cmd| {
            self.environment(cmd);
            for (k, v) in extra {
                cmd.env(k, v);
            }
        })
    }

    fn sietch(&self, args: &[&str]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_sietch"));
        self.environment(&mut cmd);
        cmd.args(args).output().unwrap()
    }
}

fn write_fake(dir: &Path, name: &str, body: &str) {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn guided_gdrive_sign_in_set_recovery_and_join_inspect() {
    let drive = FakeDrive::start();
    let sandbox = Sandbox::new();
    let fake_bin = sandbox.root().join("fake-bin");
    write_fake(
        &fake_bin,
        "systemd-creds",
        r#"case "$1" in
  encrypt)
    if [ "$5" = "-" ]; then printf 'SEALED:'; cat; else printf 'SEALED:' > "$5"; cat >> "$5"; fi ;;
  decrypt)
    if [ "$4" = "-" ]; then sed 's/^SEALED://'; else sed 's/^SEALED://' "$4"; fi ;;
  *) exit 1 ;;
esac"#,
    );
    let path_env = format!(
        "{}:{}",
        fake_bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    fs::write(
        sandbox.root().join("config/sietch.toml"),
        "# Keep my comment\n[device]\nid = \"laptop\"\n",
    )
    .unwrap();
    let _daemon = sandbox.daemon(&[
        ("PATH", path_env.as_str()),
        ("SIETCH_TEST_GDRIVE_URL", drive.url()),
    ]);

    // 1. Embedded Google Drive guide matches docs/google-drive.md.
    let guide = sandbox.sietch(&["dest", "guide", "gdrive"]);
    assert!(guide.status.success(), "{}", stderr(&guide));
    assert!(
        stdout(&guide).contains("Google Drive"),
        "{}",
        stdout(&guide)
    );

    // 2. Seal client secret in keychain:// and add gdrive destination.
    let mut store = Command::new(env!("CARGO_BIN_EXE_sietch"));
    sandbox.environment(&mut store);
    let mut child = store
        .args(["secrets", "store", "drive-client-secret", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(CLIENT_SECRET.as_bytes())
        .unwrap();
    assert!(child.wait_with_output().unwrap().status.success());

    let out = sandbox.sietch(&[
        "dest",
        "add",
        "drive",
        "--plugin",
        "gdrive",
        "--client-id",
        CLIENT_ID,
        "--client-secret",
        "keychain://drive-client-secret",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));

    // 3. `dest sign-in --no-browser --save` runs through daemon's keychain://
    //    client_secret, seals the refresh token, and updates sietch.toml!
    let mut sign_in_cmd = Command::new(env!("CARGO_BIN_EXE_sietch"));
    sandbox.environment(&mut sign_in_cmd);
    let mut sign_in = sign_in_cmd
        .args(["dest", "sign-in", "drive", "--no-browser", "--save"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut err_reader = BufReader::new(sign_in.stderr.take().unwrap());
    let auth_url = loop {
        let mut line = String::new();
        assert!(err_reader.read_line(&mut line).unwrap() > 0);
        if let Some(rest) = line.trim().strip_prefix("http") {
            break format!("http{rest}");
        }
    };
    let agent = ureq::Agent::config_builder()
        .proxy(None)
        .build()
        .new_agent();
    agent.get(&auth_url).call().unwrap();
    let done = sign_in.wait_with_output().unwrap();
    assert!(done.status.success(), "{}{}", stdout(&done), stderr(&done));
    assert!(
        stdout(&done).contains("keychain://drive-token"),
        "{}",
        stdout(&done)
    );

    // 4. Generate & save strong repository password and attach via `dest set` preserving comments.
    let generated = sandbox.sietch(&["secrets", "generate", "drive-pw", "--save"]);
    assert!(generated.status.success(), "{}", stderr(&generated));
    let set = sandbox.sietch(&["dest", "set", "drive", "--password", "keychain://drive-pw"]);
    assert!(set.status.success(), "{}", stderr(&set));
    let config_text = fs::read_to_string(sandbox.root().join("config/sietch.toml")).unwrap();
    assert!(config_text.contains("# Keep my comment"), "{config_text}");
    assert!(
        config_text.contains("token = \"keychain://drive-token\""),
        "{config_text}"
    );
    assert!(
        config_text.contains("password = \"keychain://drive-pw\""),
        "{config_text}"
    );

    // 5. `dest sign-in --raw` prints only the refresh token on stdout.
    let mut raw_cmd = Command::new(env!("CARGO_BIN_EXE_sietch"));
    sandbox.environment(&mut raw_cmd);
    let mut raw = raw_cmd
        .args(["dest", "sign-in", "drive", "--no-browser", "--raw"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut raw_err = BufReader::new(raw.stderr.take().unwrap());
    let mut url_line = String::new();
    raw_err.read_line(&mut url_line).unwrap();
    agent.get(url_line.trim()).call().unwrap();
    let raw_out = raw.wait_with_output().unwrap();
    assert!(raw_out.status.success(), "{}", stderr(&raw_out));
    assert_eq!(stdout(&raw_out).trim(), REFRESH_TOKEN);

    // 6. Recovery summary classifies password/client_secret as local_only and refresh token as replaceable.
    let rec = sandbox.sietch(&["secrets", "recovery", "--json"]);
    assert!(rec.status.success(), "{}", stderr(&rec));
    let rec_json: serde_json::Value = serde_json::from_slice(&rec.stdout).unwrap();
    let items = rec_json["items"].as_array().unwrap();
    assert!(
        items
            .iter()
            .any(|i| i["label"] == "drive repository password" && i["tier"] == "local_only")
    );
    assert!(items.iter().any(|i| i["label"] == "drive Google Drive sign-in token" && i["tier"] == "replaceable"));

    // 7. `join --inspect` detects missing op:// provider from an invite.
    let invite_file = sandbox.root().join("invite.toml");
    fs::write(
        &invite_file,
        format!(
            "sietch_invite = 2\n\
             device = \"desk\"\n\
             from = \"laptop\"\n\
             from_signing_key = \"{}\"\n\
             from_encryption_key = \"{}\"\n\
             secret = \"{}\"\n\n\
             [destination.drive]\n\
             plugin = \"gdrive\"\n\
             client_id = \"id\"\n\
             client_secret = \"op://sietch/drive/client-secret\"\n",
            "00".repeat(32),
            "11".repeat(32),
            "22".repeat(32),
        ),
    )
    .unwrap();
    let inspect = sandbox.sietch(&["join", invite_file.to_str().unwrap(), "--inspect", "--json"]);
    assert!(inspect.status.success(), "{}", stderr(&inspect));
    let inspect_json: serde_json::Value = serde_json::from_slice(&inspect.stdout).unwrap();
    assert_eq!(inspect_json["missing_providers"], serde_json::json!(["op"]));
    assert_eq!(inspect_json["destinations"][0]["needs_sign_in"], true);
}

#[test]
fn desktop_invite_checks_are_live_and_incomplete_plugins_fail_closed() {
    let sandbox = Sandbox::new();
    let bin = sandbox.root().join("bin");
    write_fake(
        &bin,
        "op",
        r#"
[ "$1" = "read" ] || exit 1
[ -f "$HOME/approved" ] || { echo "approval required" >&2; exit 1; }
[ "$3" = "op://sietch/drive/client-secret" ] || exit 1
printf 'fixture-from-authorized-session'
"#,
    );
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let env = [("PATH", path.as_str()), ("OP_SERVICE_ACCOUNT_TOKEN", "")];
    let daemon = sandbox.daemon(&env);
    let invite = sandbox.root().join("setup.toml");
    let header = format!(
        "sietch_invite = 2\ndevice = 'desk'\nfrom = 'laptop'\nfrom_signing_key = '{}'\nfrom_encryption_key = '{}'\nsecret = '{}'\n[destination.cloud]\n",
        "00".repeat(32),
        "11".repeat(32),
        "22".repeat(32)
    );
    fs::write(&invite,format!("{header}plugin = 'gdrive'\nclient_id = 'id'\nclient_secret = 'op://sietch/drive/client-secret'\n")).unwrap();
    let inspect = || sandbox.sietch(&["join", invite.to_str().unwrap(), "--inspect", "--json"]);
    let report = || {
        let out = inspect();
        assert!(out.status.success(), "{}", stderr(&out));
        assert!(!stdout(&out).contains("fixture-from-authorized-session"));
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    assert_eq!(report()["missing_providers"], serde_json::json!(["op"]));
    let setup = sandbox.sietch(&[
        "secrets",
        "setup",
        "1password",
        "--vault",
        "sietch",
        "--json",
    ]);
    assert!(setup.status.success(), "{}", stderr(&setup));
    assert_eq!(report()["checks"][0]["resolvable"], false);
    let approval = sandbox.root().join("home/approved");
    fs::write(&approval, "").unwrap();
    assert_eq!(report()["checks"][0]["resolvable"], true);
    fs::remove_file(approval).unwrap();
    assert_eq!(report()["checks"][0]["resolvable"], false);
    drop(daemon);
    let _daemon = sandbox.daemon(&env);
    assert_eq!(report()["checks"][0]["provider_configured"], true);
    assert_eq!(report()["checks"][0]["resolvable"], false);
    fs::write(
        invite.as_path(),
        format!("{header}plugin = 'missing-storage'\n"),
    )
    .unwrap();
    assert!(!inspect().status.success());
}
