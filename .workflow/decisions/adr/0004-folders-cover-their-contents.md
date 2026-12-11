# ADR-0004: Folders cover their contents

Status: Accepted

## Context

[ADR-0002](0002-rule-engine-semantics.md) sets list order and pruning, leaving open what a rule matching a folder means for paths inside it. Judging every path only by rules matching the path itself would force regexes for every folder rule. Treating folder matches as covering descendants matches user expectations (like `.gitignore`) and makes pruning sound, but breaks if size, age, or `not` matchers accidentally match folders.

## Decision

1. **Inherited folder rules:** a path's matching rules are those matching it or any ancestor folder. The last matching rule with an action sets the verdict, and plan routing folds over matching rules in order.
2. **Matcher restrictions on folders:** size and age matchers only match files and symlinks, and `not` never matches a folder, so a folder's contents are evaluated individually.
3. **Single-pass folder evaluation:** the walk evaluates each folder before reading its children and carries the set of covering rules downward.
4. **Pure rule tests:** `[[test]]` blocks describe a synthetic path (kind, size, age, markers, gitignore status) instead of reading disk, so rule tests run identically in CLI, daemon, and browser WASM.

## Rationale

Folder coverage lets simple rules like `name:target`, `marker:CACHEDIR.TAG`, and `glob:~/Documents` work without regexes while keeping subtree pruning exact and preventing negation traps like `{ not = "name:*.pdf" }` from excluding entire subfolders.

## Scope

Applies to `sietch-rules`, `sietch-walk`, `sietch-wasm`, `sietch explain`, and `sietch rules test`.

## Consequences

- `explain` reports the ancestor folder a rule matched through.
- A negated rule intended to match folders (such as `not = "type:file"`) matches nothing by design.
- Property tests verify that pruning never drops files a full walk would include and that `explain` agrees with the walk.

## Related records

- [ADR-0002: Rule engine semantics](0002-rule-engine-semantics.md)
