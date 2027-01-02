//! `op://` and `systemd-creds://` run programs; these tests put fakes of them
//! first on `PATH`.
//!
//! The fakes are shell scripts, so this runs where there's a shell
//! (Windows' providers come with M13).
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
    assert_eq!(secret.expose_secret(), "correct horse");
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
    assert_eq!(secret.expose_secret(), "ops_from_tpm");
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
fn op_errors_scrub_inherited_tokens() {
    let bin = tempfile::tempdir().unwrap();
    fake(
        bin.path(),
        "op",
        r#"echo "bad token: $OP_SERVICE_ACCOUNT_TOKEN" >&2
exit 1"#,
    );
    let error = resolver(bin.path())
        .resolve(&reference("op://sietch/usb/password"))
        .unwrap_err();
    assert!(!format!("{error:?} {error}").contains("ops_test"));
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

#[test]
fn keychain_seals_and_decrypts_at_runtime_and_feeds_op_bootstrap_token() {
    let bin = tempfile::tempdir().unwrap();
    let creds_dir = tempfile::tempdir().unwrap();
    // Fake systemd-creds that wraps bytes with a recognizable prefix (no plaintext match).
    fake(
        bin.path(),
        "systemd-creds",
        r#"case "$1" in
  encrypt)
    out="$5"
    printf 'SEALED:' > "$out"
    tr 'A-Za-z' 'N-ZA-Mn-za-m' >> "$out"
    ;;
  decrypt)
    in="$4"
    sed 's/^SEALED://' "$in" | tr 'A-Za-z' 'N-ZA-Mn-za-m'
    ;;
  *)
    echo "unexpected: $*" >&2; exit 1 ;;
esac"#,
    );
    fake(
        bin.path(),
        "op",
        r#"case "$1" in
  --version)
    echo "2.30.0"
    ;;
  vault)
    [ "$OP_SERVICE_ACCOUNT_TOKEN" = "ops_secret_token_42" ] || { echo "bad token: $OP_SERVICE_ACCOUNT_TOKEN" >&2; exit 1; }
    echo '[{"id":"v1","name":"sietch"}]'
    ;;
  read)
    [ "$OP_SERVICE_ACCOUNT_TOKEN" = "ops_secret_token_42" ] || { echo "bad token" >&2; exit 1; }
    printf 'repo-pass-99'
    ;;
  *)
    echo "unexpected: $*" >&2; exit 1 ;;
esac"#,
    );

    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = vec![PathBuf::from(bin.path())];
    dirs.extend(std::env::split_paths(&path));
    let env = Env::process().set("PATH", std::env::join_paths(dirs).unwrap());

    let token = sietch_secrets::SecretString::from("ops_secret_token_42");
    let trace = sietch_secrets::store_credential(
        creds_dir.path(),
        "1password-service-account",
        &token,
        &env,
        Duration::from_secs(5),
    )
    .unwrap();
    assert_eq!(trace.exit_code, Some(0));
    // Stored file must not contain plaintext.
    let on_disk =
        fs::read_to_string(creds_dir.path().join("1password-service-account.cred")).unwrap();
    assert!(!on_disk.contains("ops_secret_token_42"));
    assert_eq!(
        sietch_secrets::list_credentials(creds_dir.path()),
        vec!["1password-service-account".to_owned()]
    );

    let resolver = Resolver::new(env).with_credentials_dir(creds_dir.path());
    let token_ref = reference("keychain://1password-service-account");
    resolver.set_provider_token("op", Some(token_ref.clone()));

    let health = resolver.check_1password_health(Some(&token_ref));
    let sietch_secrets::OnePasswordStatus::Connected { vaults } = &health.status else {
        panic!("expected connected health: {health:?}");
    };
    assert_eq!(health.op_version.as_deref(), Some("2.30.0"));
    assert_eq!(vaults.len(), 1);
    assert_eq!(vaults[0].name, "sietch");
    // Traces must never contain the token plaintext.
    for entry in &health.traces {
        assert!(!entry.stderr.contains("ops_secret_token_42"));
        assert!(!format!("{entry:?}").contains("ops_secret_token_42"));
    }

    let traced = resolver.resolve_traced(&reference("op://sietch/drive/secret"));
    let resolved = traced.secret.unwrap();
    assert_eq!(resolved.expose_secret(), "repo-pass-99");
    for entry in &traced.traces {
        assert!(!format!("{entry:?}").contains("repo-pass-99"));
        assert!(!format!("{entry:?}").contains("ops_secret_token_42"));
    }
}

#[test]
fn desktop_approval_is_checked_again_after_restart_and_revocation() {
    use sietch_secrets::OnePasswordStatus;
    let bin = tempfile::tempdir().unwrap();
    let approval = bin.path().join("approved");
    fake(
        bin.path(),
        "op",
        r#"
[ -z "$OP_SERVICE_ACCOUNT_TOKEN" ] || exit 2
if [ "$1" = --version ]; then echo 2.30; exit 0; fi
[ -f "$APPROVAL" ] || { echo 'locked or revoked' >&2; exit 1; }
case "$1" in
vault) echo '[{"id":"v1","name":"Backup"}]' ;;
read) printf 'fixture-value' ;;
*) exit 2 ;;
esac"#,
    );
    let env = Env::process()
        .set("PATH", bin.path())
        .set("OP_SERVICE_ACCOUNT_TOKEN", "")
        .set("APPROVAL", &approval);
    let secret = reference("op://Backup/repo/password");
    let session = Resolver::new(env.clone());
    assert!(matches!(
        session.check_1password_health(None).status,
        OnePasswordStatus::Failed { .. }
    ));
    fs::write(&approval, "").unwrap();
    assert!(matches!(
        session.check_1password_health(None).status,
        OnePasswordStatus::Connected { .. }
    ));
    assert_eq!(
        session.resolve(&secret).unwrap().expose_secret(),
        "fixture-value"
    );
    fs::remove_file(approval).unwrap();
    let restarted = Resolver::new(env);
    assert!(matches!(
        restarted.check_1password_health(None).status,
        OnePasswordStatus::Failed { .. }
    ));
    assert!(restarted.resolve(&secret).is_err());
}
