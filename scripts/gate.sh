#!/usr/bin/env bash
# Runs the same checks CI runs on every pull request and push to main.
# Pass --quick to skip the wasm32 build and generated-file checks.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

quick=false
for arg in "$@"; do
  case "$arg" in
    --quick) quick=true ;;
    -h|--help)
      echo "Usage: scripts/gate.sh [--quick]"
      exit 0
      ;;
    *)
      echo "Unknown argument: $arg" >&2
      exit 2
      ;;
  esac
done

step() {
  printf '\n==> %s\n' "$1"
}

step "Formatting (cargo fmt --check)"
cargo fmt --all -- --check

step "Linting (cargo clippy)"
cargo clippy --workspace --all-targets -- -D warnings

step "Tests"
if cargo nextest --version >/dev/null 2>&1; then
  cargo nextest run --workspace
else
  cargo test --workspace
fi

if "$quick"; then
  printf '\nGate passed (--quick).\n'
  exit 0
fi

step "Pure crates for wasm32-unknown-unknown"
cargo build --target wasm32-unknown-unknown \
  -p sietch-types \
  -p sietch-config \
  -p sietch-rules \
  -p sietch-sched \
  -p sietch-proto \
  -p sietch-catalog

step "Generated files up to date"
# No generated files yet; CLI reference and TypeScript API checks will run here.
echo "Nothing to check yet."

printf '\nGate passed.\n'
