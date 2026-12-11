//! End-to-end tests for B-0002: native OS credential store (`keychain://`),
//! multi-provider secret onboarding, 1Password vault-list health checks, and
//! redacted debug diagnostics through the live daemon.
#![cfg(unix)]

mod common;

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::Daemon;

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

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn write_fake(dir: &Path, name: &str, body: &str) {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn run_with_stdin(sandbox: &Sandbox, args: &[&str], stdin_text: &str) -> std::process::Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sietch"));
    sandbox.environment(&mut cmd);
    let mut child = cmd
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin_text.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn keychain_and_1password_onboarding_work_live_with_redacted_diagnostics() {
    let sandbox = Sandbox::new();
    let fake_bin = sandbox.root().join("fake-bin");

    // Fake systemd-creds sealing/unsealing via rot13+prefix (never plaintext on disk).
    write_fake(
        &fake_bin,
        "systemd-creds",
        r#"case "$1" in
  encrypt)
    if [ "$5" = "-" ]; then
      printf 'SEALED:'
      tr 'A-Za-z' 'N-ZA-Mn-za-m'
    else
      printf 'SEALED:' > "$5"
      tr 'A-Za-z' 'N-ZA-Mn-za-m' >> "$5"
    fi
    ;;
  decrypt)
    if [ "$4" = "-" ]; then
      sed 's/^SEALED://' | tr 'A-Za-z' 'N-ZA-Mn-za-m'
    else
      sed 's/^SEALED://' "$4" | tr 'A-Za-z' 'N-ZA-Mn-za-m'
    fi
    ;;
  *)
    echo "unexpected systemd-creds args: $*" >&2; exit 1 ;;
esac"#,
    );

    write_fake(
        &fake_bin,
        "op",
        r#"case "$1" in
  --version)
    echo "2.30.0"
    ;;
  vault)
    if [ "$OP_SERVICE_ACCOUNT_TOKEN" = "ops_super_secret_token_xyz" ]; then
      echo '[{"id":"v1","name":"sietch"}]'
    elif [ "$OP_SERVICE_ACCOUNT_TOKEN" = "ops_empty_vault_token" ]; then
      echo '[]'
    else
      echo "[ERROR] unauthorized token $OP_SERVICE_ACCOUNT_TOKEN" >&2
      exit 1
    fi
    ;;
  read)
    [ "$OP_SERVICE_ACCOUNT_TOKEN" = "ops_super_secret_token_xyz" ] || { echo "unauthorized" >&2; exit 1; }
    if [ "$3" = "op://sietch/drive/client-secret" ]; then
      printf 'GOCSPX-ultra-secret-value-99'
    else
      echo "[ERROR] item not found for $3" >&2
      exit 1
    fi
    ;;
  *)
    echo "unexpected op args: $*" >&2; exit 1 ;;
esac"#,
    );

    let path_env = format!(
        "{}:{}",
        fake_bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let _daemon = sandbox.daemon(&[
        ("PATH", path_env.as_str()),
        ("WORK_OP_TOKEN", "ops_empty_vault_token"),
    ]);

    // 1. Store a secret in the native OS credential store and resolve live (no daemon restart).
    let out = run_with_stdin(
        &sandbox,
        &["secrets", "store", "local-repo-pw", "--stdin"],
        "my-local-pass-123\n",
    );
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    assert!(!stdout(&out).contains("my-local-pass-123"));

    let cred_file = sandbox.root().join("data/credentials/local-repo-pw.cred");
    let raw_cred = fs::read_to_string(&cred_file).unwrap();
    assert!(
        !raw_cred.contains("my-local-pass-123"),
        "plaintext leaked on disk"
    );

    let out = sandbox.sietch(&["secrets", "test", "keychain://local-repo-pw", "--verbose"]);
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    assert!(
        stdout(&out).contains("Resolved (17 bytes)"),
        "{}",
        stdout(&out)
    );
    assert!(!stdout(&out).contains("my-local-pass-123"));
    assert!(!stderr(&out).contains("my-local-pass-123"));

    // 2. Configure 1Password (read-only default) with service account token from stdin.
    let out = run_with_stdin(
        &sandbox,
        &[
            "secrets",
            "setup",
            "1password",
            "--token-stdin",
            "--vault",
            "sietch",
            "--default",
        ],
        "ops_super_secret_token_xyz\n",
    );
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    let config_text = fs::read_to_string(sandbox.root().join("config/sietch.toml")).unwrap();
    assert!(
        config_text.contains("keychain://1password-service-account"),
        "{config_text}"
    );
    assert!(
        !config_text.contains("ops_super_secret_token_xyz"),
        "plaintext token in config!"
    );
    assert!(
        !config_text.contains("writable = true"),
        "should default to read-only: {config_text}"
    );

    // 3. Configure a second provider concurrently with writable opt-in & empty vault list.
    let out = sandbox.sietch(&[
        "secrets",
        "setup",
        "1password-work",
        "--kind",
        "1password",
        "--token-ref",
        "env://WORK_OP_TOKEN",
        "--writable",
    ]);
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));

    // 4. Health check through daemon works for both populated and empty vaults, scrubbing secrets.
    let out = sandbox.sietch(&["secrets", "health", "1password", "--json"]);
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    let health: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(health["status"], "connected");
    assert_eq!(health["vaults"][0]["name"], "sietch");
    assert!(!stdout(&out).contains("ops_super_secret_token_xyz"));

    let out = sandbox.sietch(&["secrets", "health", "1password-work", "--json"]);
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    let work_health: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(work_health["status"], "connected");
    assert_eq!(work_health["vaults"].as_array().unwrap().len(), 0);

    // 5. Test an op:// reference through the daemon (never exposing value).
    let out = sandbox.sietch(&[
        "secrets",
        "test",
        "op://sietch/drive/client-secret",
        "--verbose",
    ]);
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    assert!(
        stdout(&out).contains("Resolved (28 bytes)"),
        "{}",
        stdout(&out)
    );
    assert!(!stdout(&out).contains("GOCSPX-ultra-secret-value-99"));
    assert!(!stderr(&out).contains("GOCSPX-ultra-secret-value-99"));
    assert!(!stderr(&out).contains("ops_super_secret_token_xyz"));

    // 6. Missing reference fails with redacted debug log.
    let out = sandbox.sietch(&["secrets", "test", "op://sietch/drive/missing"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("item not found"), "{}", stderr(&out));
    assert!(!stderr(&out).contains("ops_super_secret_token_xyz"));

    // 7. List and remove providers + stored credential.
    let out = sandbox.sietch(&["secrets", "ls"]);
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    assert!(stdout(&out).contains("1password-work"), "{}", stdout(&out));
    assert!(
        stdout(&out).contains("keychain://local-repo-pw"),
        "{}",
        stdout(&out)
    );

    let out = sandbox.sietch(&["secrets", "rm", "1password"]);
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    let out = sandbox.sietch(&["secrets", "rm", "local-repo-pw", "--credential"]);
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    assert!(!cred_file.exists());
}
