//! Running plain restic against repositories in tests.

use std::{path::Path, process::Command};

/// Runs plain restic against `repo` and returns what it printed, or `None`
/// when restic isn't installed. CI sets `SIETCH_REQUIRE_RESTIC`, so a
/// missing restic fails there instead of skipping.
pub fn restic(repo: &Path, password: &str, args: &[&str]) -> Option<String> {
    let output = match Command::new("restic")
        .arg("--repo")
        .arg(repo)
        .args(args)
        .env("RESTIC_PASSWORD", password)
        .env("RESTIC_CACHE_DIR", repo.with_extension("cache"))
        .output()
    {
        Ok(output) => output,
        Err(err) if std::env::var_os("SIETCH_REQUIRE_RESTIC").is_none() => {
            eprintln!("skipping the plain restic check: {err}");
            return None;
        }
        Err(err) => panic!("restic is required here: {err}"),
    };
    assert!(
        output.status.success(),
        "restic {args:?} failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Plain restic reads every byte of the repository and finds nothing wrong.
pub fn restic_check(repo: &Path, password: &str) {
    restic(repo, password, &["check", "--read-data"]);
}
