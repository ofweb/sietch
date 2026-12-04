# 0004: Folders cover their contents

- Status: accepted
- Date: 2026-12-04

## Context

[ADR 0002](0002-rule-engine-semantics.md) settles list order (last match
wins) and pruning, but not what a rule matching a *folder* means for the
paths inside it. Two readings were possible:

1. Every path is judged only by the rules that match the path itself. Then
   `name:target` would exclude the `target` folder but not `target/x.o`, and
   people would have to write `re:/target(/|$)` for every folder rule.
2. A rule that matches a folder also matches everything inside it, like
   `.gitignore`.

The second is what people expect, and it is what makes pruning a folder
correct. But it interacts badly with matchers that are true of a folder by
accident: a folder's size or age says little about its files, and `not X` is
true of almost every folder, so `{ all = ["glob:~/Downloads/**", { not =
"name:*.pdf" }] }` would exclude a subfolder full of PDFs.

## Decision

1. **A path's rules are those that match it or any folder above it.** The
   last of them with an action decides the verdict; routing and attributes
   fold over them in order.
2. **Size and age matchers only match files and symlinks, and `not` never
   matches a folder.** A folder's contents are then judged one by one.
3. **The walk evaluates each folder before reading it** and keeps the set of
   rules covering it, so a file costs one pass over the rules it isn't
   already covered by.
4. **Rule tests describe their path** (kind, size, age, markers, gitignore
   status) instead of reading the disk, so they are pure and run in the
   browser too.

## Consequences

- `name:target`, `marker:CACHEDIR.TAG` and `glob:~/Documents` work on whole
  folders without regexes, and excluded folders are pruned unless a later
  include rule reaches inside.
- `explain` reports the folder a rule matched through.
- A rule meant to match folders by negation (`not = "type:file"`) matches
  nothing; that is the price of (2) and is documented.
- Property tests check that pruning never drops a file a full evaluation
  would include, and that `explain` agrees with the walk.
