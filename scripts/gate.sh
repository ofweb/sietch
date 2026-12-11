#!/usr/bin/env bash
# Runs the same checks CI runs on every pull request and push to main.
# Pass --quick to skip the wasm32 build, generated-file checks and the web UI
# tests. SIETCH_SKIP_WEB=1 skips the web UI (it needs Node 22 and pnpm).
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
  -p sietch-catalog \
  -p sietch-wasm \
  -p sietch-plugin

step "Generated files up to date"
# web/src/api.generated.ts is compared with the protocol by
# crates/sietch-web/tests/api_types.rs, which the tests above ran;
# SIETCH_UPDATE_GENERATED=1 rewrites it.
echo "web/src/api.generated.ts: checked by the sietch-web tests."

if [[ "${SIETCH_SKIP_WEB:-}" == "1" ]]; then
  printf '
Skipping the web UI (SIETCH_SKIP_WEB=1).
'
else
  step "Web UI: typecheck, build and browser tests"
  (cd web && pnpm install --frozen-lockfile && pnpm build)
  # The binary embeds web/dist, so it is rebuilt after the UI.
  cargo build -p sietch-cli
  (cd web && pnpm test)
fi

printf '\nGate passed.\n'
