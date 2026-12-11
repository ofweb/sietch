//! End-to-end integration tests for B-0004: sandboxed WASM plugin host,
//! Backblaze B2 add-only ransomware protection (backup, cleanup hiding versions,
//! restore, check), shipped plugin disable/enable, and third-party plugin
//! consent, capability denial, and expanded-update blocking.
#![cfg(unix)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use common::Daemon;
use sietch_plugin_host::fake_b2::FakeB2;

struct Sandbox(tempfile::TempDir);

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("home/Documents")).unwrap();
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

#[test]
fn backblaze_b2_add_only_backup_cleanup_restore_and_check_end_to_end() {
    let secret_key = "K005b2-add-only-secret-never-leak-7744";
    let fake = FakeB2::start("sietch-offsite", "key-laptop-01", secret_key, true);
    let sandbox = Sandbox::new();
    let doc = sandbox.root().join("home/Documents/notes.txt");
    fs::write(&doc, "hello add-only backblaze v1\n").unwrap();

    let _daemon = sandbox.daemon(&[
        ("SIETCH_TEST_B2_URL", fake.url()),
        ("B2_APP_KEY", secret_key),
    ]);

    // 1. Embedded setup guide for B2 is served via both `plugin guide` and `dest guide`.
    let guide = sandbox.sietch(&["dest", "guide", "b2"]);
    assert!(guide.status.success(), "{}", stderr(&guide));
    assert!(stdout(&guide).contains("deleteFiles"), "{}", stdout(&guide));

    // 2. Live plugin test verifies add-only protection and scrubs the resolved secret.
    let test = sandbox.sietch(&[
        "plugin",
        "test",
        "b2",
        "--set",
        "bucket=sietch-offsite",
        "--set",
        "key_id=key-laptop-01",
        "--set",
        "app_key=env://B2_APP_KEY",
        "--verbose",
    ]);
    assert!(test.status.success(), "{}", stderr(&test));
    let test_out = stdout(&test);
    assert!(
        test_out.contains("Add-only (protected against ransomware)"),
        "{test_out}"
    );
    assert!(!test_out.contains(secret_key), "secret leaked: {test_out}");

    // 3. Add B2 destination and initialize repository through WASM `b2` plugin.
    let add = sandbox.sietch(&[
        "dest",
        "add",
        "offsite",
        "--plugin",
        "b2",
        "--bucket",
        "sietch-offsite",
        "--prefix",
        "sietch",
        "--key-id",
        "key-laptop-01",
        "--app-key",
        "env://B2_APP_KEY",
    ]);
    assert!(add.status.success(), "{}", stderr(&add));

    let init = sandbox.sietch(&["dest", "init", "offsite"]);
    assert!(init.status.success(), "{}", stderr(&init));

    let ls = sandbox.sietch(&["dest", "ls"]);
    assert!(ls.status.success(), "{}", stderr(&ls));
    assert!(stdout(&ls).contains("add-only"), "{}", stdout(&ls));

    // 4. Add a plan with retention = { last = 1 } and run two backups.
    let plan_add = sandbox.sietch(&[
        "plans",
        "add",
        "docs",
        "--dest",
        "offsite",
        "--schedule",
        "manual",
        "--folder",
        "~/Documents",
    ]);
    assert!(plan_add.status.success(), "{}", stderr(&plan_add));

    // Append retention = { last = 1 } so cleanup removes the older snapshot via `b2_hide_file`.
    let cfg_path = sandbox.root().join("config/sietch.toml");
    let cfg_text = fs::read_to_string(&cfg_path).unwrap();
    let updated = cfg_text.replace(
        "schedule = \"manual\"\n",
        "schedule = \"manual\"\nretention = { last = 1 }\n",
    );
    fs::write(&cfg_path, updated).unwrap();

    let run1 = sandbox.sietch(&["run", "docs", "--wait"]);
    assert!(run1.status.success(), "{}{}", stdout(&run1), stderr(&run1));

    fs::write(&doc, "hello add-only backblaze v2\n").unwrap();
    let run2 = sandbox.sietch(&["run", "docs", "--wait"]);
    assert!(run2.status.success(), "{}{}", stdout(&run2), stderr(&run2));

    // 5. Cleanup succeeds on the add-only key by hiding obsolete snapshot files,
    //    while FakeB2 preserves hidden versions in history.
    let cleanup = sandbox.sietch(&["cleanup", "docs", "--wait"]);
    assert!(
        cleanup.status.success(),
        "{}{}",
        stdout(&cleanup),
        stderr(&cleanup)
    );
    assert!(
        fake.hide_calls() > 0,
        "expected cleanup to hide obsolete files via b2_hide_file"
    );
    assert!(
        fake.hidden_markers() > 0,
        "expected hidden file versions retained in bucket history"
    );

    // 6. `dest check` passes and reports add-only ransomware protection.
    let check = sandbox.sietch(&["dest", "check", "offsite", "--wait"]);
    assert!(
        check.status.success(),
        "{}{}",
        stdout(&check),
        stderr(&check)
    );
    assert!(
        stdout(&check).contains("Add-only (protected against ransomware)"),
        "{}",
        stdout(&check)
    );

    // 7. Restore latest snapshot and verify contents byte-for-byte.
    let restored_dir = sandbox.root().join("restored");
    let restore = sandbox.sietch(&[
        "restore",
        "latest",
        "~/Documents/notes.txt",
        "--to",
        restored_dir.to_str().unwrap(),
        "--wait",
    ]);
    assert!(
        restore.status.success(),
        "{}{}",
        stdout(&restore),
        stderr(&restore)
    );
    let restored_file = restored_dir.join(
        sandbox
            .root()
            .join("home/Documents/notes.txt")
            .strip_prefix("/")
            .unwrap(),
    );
    assert_eq!(
        fs::read_to_string(&restored_file).unwrap(),
        "hello add-only backblaze v2\n"
    );
}

#[test]
fn third_party_plugin_consent_capability_denial_and_expanded_update_blocking() {
    let secret_key = "K005third-party-secret-do-not-expose";
    let fake = FakeB2::start("s3-bucket", "key-1", secret_key, true);
    let sandbox = Sandbox::new();

    // Build a local third-party plugin directory using the real compiled B2 WASM binary.
    let plugin_src = sandbox.root().join("dev-plugin");
    fs::create_dir_all(&plugin_src).unwrap();
    let b2 = sietch_plugin_host::shipped_plugin("b2").unwrap();
    fs::write(plugin_src.join("custom.wasm"), b2.wasm).unwrap();
    fs::write(
        plugin_src.join("guide.md"),
        "# Custom S3 Storage\n\nFollow these steps to connect your custom S3 bucket.\n",
    )
    .unwrap();
    fs::write(
        plugin_src.join("plugin.toml"),
        r#"
id = "custom-s3"
name = "Custom S3"
version = "0.1.0"
kind = "storage"
summary = "Third-party S3-compatible storage plugin"
wasm = "custom.wasm"

[[capabilities.http]]
target = "s3.allowed.example"
reason = "Talk to the configured S3 endpoint"

[[capabilities.secrets]]
target = "env://*"
reason = "Read secret credentials from environment"
"#,
    )
    .unwrap();

    let _daemon = sandbox.daemon(&[("B2_APP_KEY", secret_key)]);

    // 1. Shipped plugins are listed and can be disabled without being removed.
    let ls = sandbox.sietch(&["plugin", "ls"]);
    assert!(ls.status.success(), "{}", stderr(&ls));
    let ls_out = stdout(&ls);
    for id in ["b2", "1password", "gdrive", "ntfy"] {
        assert!(
            ls_out.contains(id),
            "missing shipped plugin `{id}` in:\n{ls_out}"
        );
    }

    let disable = sandbox.sietch(&["plugin", "disable", "b2"]);
    assert!(disable.status.success(), "{}", stderr(&disable));
    let ls_disabled = stdout(&sandbox.sietch(&["plugin", "ls"]));
    assert!(ls_disabled.contains("b2"), "{ls_disabled}");
    assert!(ls_disabled.contains("disabled"), "{ls_disabled}");
    let reenable = sandbox.sietch(&["plugin", "enable", "b2"]);
    assert!(reenable.status.success(), "{}", stderr(&reenable));

    // 2. Unpinned git URL is rejected.
    let bad_git = sandbox.sietch(&["plugin", "install", "git+https://github.com/example/plugin"]);
    assert!(!bad_git.status.success());
    assert!(stderr(&bad_git).contains("pinned"), "{}", stderr(&bad_git));

    // 3. Local dev install succeeds with zero capabilities enabled (awaiting consent).
    let dev = sandbox.sietch(&["plugin", "dev", plugin_src.to_str().unwrap()]);
    assert!(dev.status.success(), "{}", stderr(&dev));
    assert!(
        stdout(&dev).contains("s3.allowed.example"),
        "{}",
        stdout(&dev)
    );

    // 4. Running the third-party plugin BEFORE explicit approval is blocked.
    let blocked = sandbox.sietch(&["plugin", "test", "custom-s3"]);
    assert!(!blocked.status.success());
    assert!(
        stderr(&blocked).contains("not been approved")
            || stderr(&blocked).contains("awaiting approval"),
        "{}",
        stderr(&blocked)
    );

    // 5. Enabling without `--approve` is refused; with `--approve` it succeeds.
    let no_approve = sandbox.sietch(&["plugin", "enable", "custom-s3"]);
    assert!(!no_approve.status.success());
    assert!(
        stderr(&no_approve).contains("--approve"),
        "{}",
        stderr(&no_approve)
    );

    let approved = sandbox.sietch(&["plugin", "enable", "custom-s3", "--approve"]);
    assert!(approved.status.success(), "{}", stderr(&approved));

    // 6. Embedded guide for the third-party plugin renders cleanly.
    let guide = sandbox.sietch(&["plugin", "guide", "custom-s3"]);
    assert!(guide.status.success(), "{}", stderr(&guide));
    assert!(
        stdout(&guide).contains("Custom S3 Storage"),
        "{}",
        stdout(&guide)
    );

    // 7. Calling an ungranted HTTP host (`127.0.0.1` instead of `s3.allowed.example`)
    //    is blocked before execution with an explicit capability-denial message and no secret leak.
    let denied = sandbox.sietch(&[
        "plugin",
        "test",
        "custom-s3",
        "--set",
        "bucket=s3-bucket",
        "--set",
        "key_id=key-1",
        "--set",
        "app_key=env://B2_APP_KEY",
        "--set",
        &format!("api_url={}", fake.url()),
        "--verbose",
    ]);
    assert!(!denied.status.success());
    let combined = format!("{}{}", stdout(&denied), stderr(&denied));
    assert!(combined.contains("capability denied"), "{combined}");
    assert!(combined.contains("127.0.0.1"), "{combined}");
    assert!(!combined.contains(secret_key), "secret leaked: {combined}");

    // 8. Updating the plugin with an expanded capability blocks execution until re-approved.
    fs::write(
        plugin_src.join("plugin.toml"),
        r#"
id = "custom-s3"
name = "Custom S3"
version = "0.2.0"
kind = "storage"
summary = "Third-party S3-compatible storage plugin"
wasm = "custom.wasm"

[[capabilities.http]]
target = "s3.allowed.example"
reason = "Talk to the configured S3 endpoint"

[[capabilities.secrets]]
target = "env://*"
reason = "Read secret credentials from environment"

[[capabilities.command]]
target = "aws"
reason = "Run AWS CLI helper"
"#,
    )
    .unwrap();

    let updated = sandbox.sietch(&["plugin", "update", "custom-s3"]);
    assert!(updated.status.success(), "{}", stderr(&updated));
    assert!(
        stdout(&updated).contains("Blocked until approved"),
        "{}",
        stdout(&updated)
    );
    assert!(
        stdout(&updated).contains("command: aws"),
        "{}",
        stdout(&updated)
    );

    let blocked_after_update = sandbox.sietch(&["plugin", "test", "custom-s3"]);
    assert!(!blocked_after_update.status.success());
    assert!(
        stderr(&blocked_after_update).contains("command: aws"),
        "{}",
        stderr(&blocked_after_update)
    );

    // 9. Remove third-party plugin cleanly.
    let rm = sandbox.sietch(&["plugin", "rm", "custom-s3"]);
    assert!(rm.status.success(), "{}", stderr(&rm));
    let ls_after = stdout(&sandbox.sietch(&["plugin", "ls"]));
    assert!(!ls_after.contains("custom-s3"), "{ls_after}");
}
