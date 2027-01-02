//! Builds the shipped WASM plugins (`plugins/*`) for `wasm32-unknown-unknown`
//! and copies their `.wasm` binaries into `OUT_DIR` so `sietch-plugin-host`
//! embeds them directly into the `sietch` binary.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const SHIPPED: &[(&str, &str)] = &[
    ("sietch-plugin-b2", "b2"),
    ("sietch-plugin-1password", "1password"),
    ("sietch-plugin-gdrive", "gdrive"),
    ("sietch-plugin-ntfy", "ntfy"),
];

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf();
    let plugins_dir = repo_root.join("plugins");
    let plugins_manifest = plugins_dir.join("Cargo.toml");
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));

    println!("cargo:rerun-if-env-changed=SIETCH_PREBUILT_PLUGINS_DIR");
    if let Ok(prebuilt) = env::var("SIETCH_PREBUILT_PLUGINS_DIR")
        && !prebuilt.is_empty()
    {
        let prebuilt_dir = PathBuf::from(prebuilt);
        for &(_, short) in SHIPPED {
            let src = prebuilt_dir.join(format!("{short}.wasm"));
            println!("cargo:rerun-if-changed={}", src.display());
            let dest = out_dir.join(format!("{short}.wasm"));
            fs::copy(&src, &dest).unwrap_or_else(|err| {
                panic!(
                    "failed to copy prebuilt plugin `{short}` from `{}` to `{}`: {err}",
                    src.display(),
                    dest.display()
                )
            });
        }
        return;
    }

    // Rerun when any shipped plugin source or shared ABI changes.
    println!("cargo:rerun-if-changed={}", plugins_manifest.display());
    println!(
        "cargo:rerun-if-changed={}",
        repo_root.join("crates/sietch-plugin/src/lib.rs").display()
    );
    for sub in ["sdk", "b2", "1password", "gdrive", "ntfy"] {
        println!(
            "cargo:rerun-if-changed={}",
            plugins_dir.join(sub).join("Cargo.toml").display()
        );
        println!(
            "cargo:rerun-if-changed={}",
            plugins_dir.join(sub).join("src/lib.rs").display()
        );
    }
    for doc in [
        "docs/backblaze-b2.md",
        "docs/1password.md",
        "docs/google-drive.md",
        "docs/ntfy.md",
    ] {
        println!("cargo:rerun-if-changed={}", repo_root.join(doc).display());
    }

    // Use a separate target directory inside `OUT_DIR` so custom
    // `CARGO_TARGET_DIR` / packaged builds work without deadlocking the outer
    // workspace's Cargo build lock.
    let plugin_target = out_dir.join("plugin-wasm-target");
    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());

    let mut cmd = Command::new(cargo);
    cmd.arg("build")
        .arg("--manifest-path")
        .arg(&plugins_manifest)
        .arg("--target")
        .arg("wasm32-unknown-unknown")
        .arg("--release")
        .arg("--target-dir")
        .arg(&plugin_target);

    // Strip only outer host-target / clippy flags while preserving network,
    // offline, registry, proxy, and CARGO_HOME configuration.
    for (k, _) in env::vars() {
        let strip = matches!(
            k.as_str(),
            "CARGO_TARGET_DIR"
                | "CARGO_BUILD_TARGET"
                | "CARGO_ENCODED_RUSTFLAGS"
                | "CARGO_MAKEFLAGS"
                | "RUSTFLAGS"
                | "RUSTC"
                | "RUSTC_WRAPPER"
                | "RUSTC_WORKSPACE_WRAPPER"
                | "RUSTC_LINKER"
                | "TARGET"
                | "HOST"
                | "OPT_LEVEL"
                | "DEBUG"
                | "PROFILE"
                | "OUT_DIR"
        ) || k.starts_with("CARGO_CFG_")
            || k.starts_with("CARGO_PKG_")
            || k.starts_with("CARGO_FEATURE_")
            || k.starts_with("CARGO_MANIFEST_");
        if strip {
            cmd.env_remove(&k);
        }
    }

    let status = cmd
        .status()
        .expect("failed to run `cargo build` for shipped WASM plugins");
    assert!(
        status.success(),
        "building shipped WASM plugins failed with {status}"
    );

    let wasm_out = plugin_target.join("wasm32-unknown-unknown").join("release");
    for &(pkg, short) in SHIPPED {
        let wasm_file = wasm_out.join(format!("{}.wasm", pkg.replace('-', "_")));
        let dest = out_dir.join(format!("{short}.wasm"));
        fs::copy(&wasm_file, &dest).unwrap_or_else(|err| {
            panic!(
                "failed to copy shipped plugin `{}` from `{}` to `{}`: {err}",
                short,
                wasm_file.display(),
                dest.display()
            )
        });
    }
}
