// Builds the rule engine (`crates/sietch-wasm`) for the browser and copies
// it to src/engine/sietch.wasm, where the app imports it from.
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const web = join(dirname(fileURLToPath(import.meta.url)), "..");
const root = join(web, "..");
const target = join(root, "target", "wasm");

// Run from sietch-web's build script, this inherits cargo's variables for
// that build (its target, profile, flags); the engine is a build of its own.
const env = Object.fromEntries(
  Object.entries(process.env).filter(
    ([key]) =>
      key === "CARGO_HOME" ||
      !(
        key.startsWith("CARGO_") ||
        ["TARGET", "HOST", "OUT_DIR", "PROFILE", "OPT_LEVEL", "DEBUG", "NUM_JOBS", "RUSTFLAGS"].includes(key)
      ),
  ),
);

execFileSync(
  "cargo",
  [
    "build",
    "--quiet",
    "--package",
    "sietch-wasm",
    "--target",
    "wasm32-unknown-unknown",
    "--profile",
    "wasm",
    "--target-dir",
    target,
  ],
  { cwd: root, env, stdio: "inherit" },
);
mkdirSync(join(web, "src", "engine"), { recursive: true });
copyFileSync(
  join(target, "wasm32-unknown-unknown", "wasm", "sietch_wasm.wasm"),
  join(web, "src", "engine", "sietch.wasm"),
);
