# ADR-0015: Rules in the browser, saving through tests, and config history

Status: Accepted

## Context

Editing rules in the web UI requires instant validation, live rule-test evaluation, and comment-preserving TOML rewrites while typing, plus disk-backed previews on the daemon, safety against saving edits that break passing tests, and lightweight undo without adding a `git` dependency.

## Decision

1. **In-browser WASM rule engine (`sietch-wasm`):** compiles pure `sietch-config` and `sietch-rules` to `wasm32-unknown-unknown` (`--profile wasm`, LTO, `panic = abort`) behind a minimal three-export JSON ABI (`sietch_input`, `sietch_call`, `sietch_output`; no `wasm-bindgen`, with `#[expect(unsafe_code)]` only on the three FFI exports). Supports `check`, `edit` (comment-preserving `toml_edit`), and `validate`, sharing generated TypeScript types via `sietch-proto`.
2. **Staged previews on the daemon:** `preview` and `explain` accept staged config file texts and walk this device's disk off-core in the daemon (the CLI runs them locally while still mapping to the protocol for parity).
3. **Test-gated saves:** `config set` compares rule tests before and after an edit (matched by test definition, not line number) and refuses saves that regress a previously passing test. Already-failing tests do not block unrelated edits. The UI runs the same check in WASM before submitting.
4. **JSON config history (`.history/`):** every sietch config mutation (`config set`, `dest add|rm`, `plans add`, `join`, revert) records timestamp, summary, written files, and previous file contents in `<config>/.history/<n>.json`, keeping the newest 200 entries. `sietch config history` and `sietch config revert <n>` (and UI Undo) restore prior text; reverting is itself a recorded change and skips the test gate.

## Rationale

Running the exact Rust rule/config crates in WASM gives zero-latency keystroke feedback and guaranteed parity between browser review and daemon writes, while JSON snapshots provide simple undo without git overhead.

## Scope

Applies to `sietch-wasm`, `sietch-config`, `sietch-daemon`, `sietch config history|revert|set`, and the web UI Rules page.

## Consequences

- Hand edits outside sietch are not recorded in `.history/` and are overwritten on revert (shown in UI diff review).
- The browser computes diffs against a history entry's stored "before" text on demand.

## Related records

- [ADR-0001: One binary and three-layer crate layout](0001-one-binary-and-crate-layout.md)
- [ADR-0002: Rule engine semantics](0002-rule-engine-semantics.md)
- [ADR-0013: Web UI API, sign-in and live updates](0013-web-ui-api-and-sign-in.md)
