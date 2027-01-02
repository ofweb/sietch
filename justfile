# Run `just` to list the recipes. See README.md for what each is for.

set shell := ["bash", "-euo", "pipefail", "-c"]

root := justfile_directory()
bin := root / "target/debug/sietch"

# A computer of its own for trying sietch out: config, data and socket under
# .sandbox/, so the setup in ~/.config/sietch is never touched. It still
# reads your real files, and only ever writes backups to destinations you add.

sandbox := root / ".sandbox"
sandbox_env := "SIETCH_CONFIG_DIR=" + sandbox / "config" + " SIETCH_HOME=" + sandbox / "data" + " XDG_RUNTIME_DIR=" + sandbox / "run" + " SIETCH_UI_LISTEN=127.0.0.1:" + sandbox_port
sandbox_port := "7458"

[private]
default:
    @just --list --unsorted

# Build the web UI and the `sietch` binary that embeds it (debug)
build: web
    cargo build -p sietch-cli

# Build an optimized `sietch` in target/release
release: web
    cargo build --release -p sietch-cli

# Install `sietch` to ~/.local/bin and its systemd user units
install: release
    install -Dm755 target/release/sietch ~/.local/bin/sietch
    ~/.local/bin/sietch daemon install

# Build the web UI into web/dist, where the binary embeds it from
web:
    cd web && pnpm install --frozen-lockfile && pnpm build

# Start a daemon in .sandbox/ in the foreground; Ctrl-C stops it
try: build
    mkdir -p {{ sandbox }}/config {{ sandbox }}/data {{ sandbox }}/run {{ sandbox }}/backups
    @echo "Sandbox daemon: http://127.0.0.1:{{ sandbox_port }} (run \`just ui\` in another terminal to sign in)"
    @echo "A folder for backups to go in: {{ sandbox }}/backups"
    @{{ sandbox_env }} {{ bin }} daemon run

# Open the sandbox daemon's web UI, signed in
ui:
    @{{ sandbox_env }} {{ bin }} ui

# Run any sietch command against the sandbox, like `just sietch status`
sietch *args:
    @{{ sandbox_env }} {{ bin }} {{ args }}

# Delete the sandbox: its config, device key, catalog and backups
reset:
    rm -rf {{ sandbox }}

# Compile Rune for development and serve it against the sandbox daemon (`just try`)
dev:
    @echo "Sign in at the link below, then use http://localhost:5173:"
    @{{ sandbox_env }} {{ bin }} ui --no-browser | sed 's|http://127.0.0.1:{{ sandbox_port }}|http://localhost:5173|'
    cd web && SIETCH_DAEMON=http://127.0.0.1:{{ sandbox_port }} pnpm dev

# Rust tests, without rebuilding the web UI
test:
    SIETCH_SKIP_WEB=1 cargo test --workspace

# The web UI's browser tests (Playwright), against real daemons
test-web: build
    cd web && pnpm test

# Format the Rust code
fmt:
    cargo fmt --all
    cd ui && cargo fmt

# Clippy, as CI runs it
lint:
    cargo clippy --workspace --all-targets -- -D warnings
    cd ui && cargo clippy --locked --all-targets -- -D warnings

# Every check CI runs; `just gate --quick` skips wasm and the web UI
gate *args:
    ./scripts/gate.sh {{ args }}

# Drive Rune controls without a browser or daemon
test-ui:
    cd ui && cargo test --locked

# Render the sample device without touching real backups
snapshot-ui:
    cd ui && cargo run --locked --features snapshots -- --snap target/overview.png

# Open the Rune UI for the local daemon
desktop:
    cd ui && cargo run --locked
