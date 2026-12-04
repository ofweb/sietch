# 0002: Rule engine semantics: list order and subtree pruning

- Status: accepted
- Date: 2026-12-04

## Context

sietch uses a single ordered rule system to decide both *which* files are backed
up and *which plans* and attributes (`hooks`, `retention` overrides) apply to
them. Two ordering models were considered: numeric priorities per rule vs.
explicit list order. Numeric priorities avoided moving other rules when adding
one, but forced users to invent and manage numbers and introduced conflict ties
when two rules shared a priority. Meanwhile, the UI forbids drag-and-drop
everywhere.

## Decision

1. **Default exclude:** nothing is backed up unless an enabled rule includes it.
2. **List order, last match wins:** rules are stored in order in TOML
   (`[[rule]]`) and evaluated top to bottom. For include/exclude verdicts and
   for each attribute (`to`, `hooks`, `retention`), the last matching rule wins.
   `to_add` and `to_remove` adjust the plan list rather than replacing it.
   Because every rule occupies a distinct position, there are no ties.
3. **Rule names:** each rule has an optional unique `name` used in the UI,
   `sietch explain`, and previews alongside its 1-based position.
4. **No dragging:** rules are reordered via `sietch rules mv` (using `toml_edit`
   to preserve comments) and in the UI via up/down arrows and a position menu,
   matching the queue.
5. **Subtree pruning with re-include support:** when a folder is excluded, the
   walker skips descending into it *unless* a later include rule could match a
   path inside it. Glob prefixes determine reachability statically; regex and
   plugin matchers conservatively keep the walk going.
6. **Job priority is not a rule attribute:** job priority belongs to plans and
   items, not file-selection rules.

## Consequences

- Rule evaluation is deterministic and immediately readable: what you see lower
  in the list overrides what sits above it.
- Re-including a specific file inside an excluded directory works without
  sacrificing fast pruning for common build/cache directories (as long as no
  later include rule can match inside them).
- Rule edits that reorder entries rewrite array order through `toml_edit`.
