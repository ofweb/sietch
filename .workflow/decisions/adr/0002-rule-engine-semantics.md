# ADR-0002: Rule engine semantics: list order and subtree pruning

Status: Accepted

## Context

Sietch uses one ordered rule system to decide both which files are backed up and which plans they route to. Numeric priorities force users to manage arbitrary numbers and create conflict ties, while the UI forbids drag-and-drop everywhere.

## Decision

1. **Default exclude:** nothing is backed up unless an enabled rule includes it.
2. **List order, last match wins:** rules live in order in TOML (`[[rule]]`) and evaluate top to bottom. For include/exclude verdicts and plan routing (`to`), the last matching rule wins; `to_add` and `to_remove` adjust the plan list without replacing it. Because each rule has a unique position, ties cannot occur.
3. **Rule names:** each rule has an optional unique `name` shown alongside its 1-based position in the UI, `sietch explain`, and previews.
4. **No dragging:** rules reorder via `sietch rules mv` (preserving comments via `toml_edit`) and in the UI via move up/down controls and a position menu.
5. **Subtree pruning with re-include support:** when a folder is excluded, the walker skips descending into it unless a later include rule can match inside it. Glob prefixes determine reachability statically; regex and plugin matchers conservatively keep walking.
6. **Rules only select and route:** job priority, hooks, and retention live on plans and items, not rules, because restic applies retention to whole snapshots.

## Rationale

List order is deterministic, tie-free, and immediately readable: lower rules override higher ones. Static subtree pruning skips build and cache trees quickly while still supporting specific re-includes.

## Scope

Applies to `sietch-rules`, `sietch-walk`, `sietch-wasm`, CLI rule commands, and the web UI Rules page.

## Consequences

- Reordering rules rewrites array order through `toml_edit`.
- Folders cover their contents under the matcher constraints in [ADR-0004](0004-folders-cover-their-contents.md).

## Related records

- [ADR-0004: Folders cover their contents](0004-folders-cover-their-contents.md)
- [ADR-0015: Rules in the browser and config history](0015-rules-in-the-browser.md)
