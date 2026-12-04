# 0002: Rule engine semantics: list order and subtree pruning

- Status: accepted (amended 2026-12-04: rules no longer set hooks or retention)
- Date: 2026-12-04

## Context

sietch uses a single ordered rule system to decide both *which* files are backed
up and *which plans* they go to. Two ordering models were considered: numeric priorities per rule vs.
explicit list order. Numeric priorities avoided moving other rules when adding
one, but forced users to invent and manage numbers and introduced conflict ties
when two rules shared a priority. Meanwhile, the UI forbids drag-and-drop
everywhere.

## Decision

1. **Default exclude:** nothing is backed up unless an enabled rule includes it.
2. **List order, last match wins:** rules are stored in order in TOML
   (`[[rule]]`) and evaluated top to bottom. For include/exclude verdicts and
   for the plan list (`to`), the last matching rule wins.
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
6. **Rules only select and route:** job priority, hooks and retention belong
   to plans and items, not to rules.

## Amendment: no hooks or retention on rules

Rules first also set hooks and a retention override per path (`set = { ...
}`). Retention can't work that way: restic keeps or removes whole snapshots,
and one plan run makes one snapshot, so part of a plan can't have its own
retention. Hooks per path duplicated items, which already carry hooks (the
Minecraft world is an item). Both now live on plans and items only.

## Consequences

- Rule evaluation is deterministic and immediately readable: what you see lower
  in the list overrides what sits above it.
- Re-including a specific file inside an excluded directory works without
  sacrificing fast pruning for common build/cache directories (as long as no
  later include rule can match inside them).
- Rule edits that reorder entries rewrite array order through `toml_edit`.
