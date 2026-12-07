//! Embeds `web/dist`. When it's missing and pnpm is around, builds it
//! first; without pnpm, or with `SIETCH_SKIP_WEB=1`, the binary gets a page
//! saying the UI wasn't built.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

fn content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
    {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        "webmanifest" => "application/manifest+json",
        _ => "application/octet-stream",
    }
}

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files(&path, out);
        } else {
            out.push(path);
        }
    }
}

fn build(web: &Path) {
    let pnpm = if cfg!(windows) { "pnpm.cmd" } else { "pnpm" };
    let run = |args: &[&str]| {
        Command::new(pnpm)
            .args(args)
            .current_dir(web)
            .status()
            .is_ok_and(|s| s.success())
    };
    if !run(&["install", "--frozen-lockfile"]) || !run(&["build"]) {
        println!("cargo::warning=couldn't build the web UI with pnpm; embedding a placeholder");
    }
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let web = manifest.join("../../web");
    let dist = web.join("dist");
    println!("cargo::rerun-if-changed={}", dist.display());
    println!("cargo::rerun-if-env-changed=SIETCH_SKIP_WEB");
    let skip = std::env::var_os("SIETCH_SKIP_WEB").is_some_and(|v| v == "1");
    if !skip && !dist.join("index.html").exists() && web.join("package.json").exists() {
        build(&web);
    }
    let mut paths = Vec::new();
    if !skip {
        files(&dist, &mut paths);
    }
    paths.sort();
    let mut code = String::from("pub static ASSETS: &[(&str, &[u8], &str)] = &[\n");
    for path in &paths {
        println!("cargo::rerun-if-changed={}", path.display());
        let relative = path
            .strip_prefix(&dist)
            .unwrap()
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        writeln!(
            code,
            "    ({relative:?}, include_bytes!({:?}), {:?}),",
            path.canonicalize().unwrap(),
            content_type(path)
        )
        .unwrap();
    }
    code.push_str("];\n");
    let built = paths.iter().any(|p| p.ends_with("index.html"));
    writeln!(code, "pub const BUILT: bool = {built};").unwrap();
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("assets.rs");
    std::fs::write(out, code).unwrap();
}
