//! `op://` and `systemd-creds://` run programs; these tests put fakes of them
//! first on `PATH`.
//!
//! The fakes are shell scripts, so this runs where there's a shell
//! (Windows' providers come with M12).
#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};

use sietch_secrets::{Env, Problem, Resolver};
use sietch_types::SecretRef;

fn fake(dir: &Path, name: &str, script: &str) {
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn resolver(bin: &Path) -> Resolver {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = vec![PathBuf::from(bin)];
    dirs.extend(std::env::split_paths(&path));
    Resolver::new(
        Env::process()
            .set("PATH", std::env::join_paths(dirs).unwrap())
            .set("OP_SERVICE_ACCOUNT_TOKEN", "ops_test"),
    )
}

fn reference(s: &str) -> SecretRef {
    SecretRef::new(s).unwrap()
}

#[test]
fn op_references_are_read_with_op() {
    let bin = tempfile::tempdir().unwrap();
    // Answers only the exact call sietch makes, with the token it is given.
    fake(
        bin.path(),
        "op",
        r#"[ "$OP_SERVICE_ACCOUNT_TOKEN" = ops_test ] || { echo "not signed in" >&2; exit 1; }
[ "$1 $2 $3" = "read --no-newline op://sietch/usb/password" ] || { echo "unexpected: $*" >&2; exit 1; }
printf 'correct horse'"#,
    );
    let secret = resolver(bin.path())
        .resolve(&reference("op://sietch/usb/password"))
        .unwrap();
    assert_eq!(secret.expose(), "correct horse");
}

#[test]
fn systemd_credentials_are_read_with_systemd_creds() {
    let bin = tempfile::tempdir().unwrap();
    fake(
        bin.path(),
        "systemd-creds",
        r#"[ "$1 $2" = "cat op-token" ] || { echo "unexpected: $*" >&2; exit 1; }
echo ops_from_tpm"#,
    );
    let secret = resolver(bin.path())
        .resolve(&reference("systemd-creds://op-token"))
        .unwrap();
    assert_eq!(secret.expose(), "ops_from_tpm");
}

#[test]
fn failures_name_the_reference_and_never_the_value() {
    let bin = tempfile::tempdir().unwrap();
    // Prints the value and then fails: what it printed must not leak.
    fake(
        bin.path(),
        "op",
        "printf 'correct horse'\necho \"[ERROR] item isn't in vault sietch\" >&2\nexit 1",
    );
    let err = resolver(bin.path())
        .resolve(&reference("op://sietch/usb/password"))
        .unwrap_err();
    let message = err.to_string();
    assert!(
        message.starts_with("can't read secret `op://sietch/usb/password`: `op` failed"),
        "{message}"
    );
    assert!(message.contains("item isn't in vault sietch"), "{message}");
    assert!(!message.contains("correct horse"), "{message}");
    assert!(!format!("{err:?}").contains("correct horse"));
}

#[test]
fn a_missing_program_is_reported() {
    let empty = tempfile::tempdir().unwrap();
    let resolver = Resolver::new(Env::process().set("PATH", empty.path()));
    let err = resolver
        .resolve(&reference("op://sietch/usb/password"))
        .unwrap_err();
    assert!(
        matches!(err.problem, Problem::Spawn { program: "op", .. }),
        "{err}"
    );
}

#[test]
fn a_hung_program_is_given_up_on() {
    let bin = tempfile::tempdir().unwrap();
    fake(bin.path(), "op", "sleep 30");
    let start = std::time::Instant::now();
    let err = resolver(bin.path())
        .with_timeout(Duration::from_millis(200))
        .resolve(&reference("op://sietch/usb/password"))
        .unwrap_err();
    assert!(
        matches!(err.problem, Problem::TimedOut { program: "op", .. }),
        "{err}"
    );
    assert!(start.elapsed() < Duration::from_secs(5));
}
