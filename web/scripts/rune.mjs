import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const cwd = fileURLToPath(new URL("../../ui/", import.meta.url));
const env = { ...process.env };
for (const key of Object.keys(env)) {
  if (
    (key.startsWith("CARGO_") && key !== "CARGO_HOME") ||
    ["RUSTUP_TOOLCHAIN", "RUSTFLAGS", "TARGET", "HOST", "OUT_DIR", "PROFILE"].includes(key)
  ) {
    delete env[key];
  }
}
const run = (cmd, args) => execFileSync(cmd, args, { cwd, env, stdio: "inherit" });
const debug = process.argv.includes("--debug");
const target = "wasm32-unknown-unknown";
run("cargo", ["build", "--locked", "--lib", "--target", target, ...(debug ? [] : ["--release"])]);
run("wasm-bindgen", [
  "--target",
  "web",
  "--no-typescript",
  "--out-dir",
  "../web/public/rune",
  `target/${target}/${debug ? "debug" : "release"}/sietch_ui.wasm`,
]);
