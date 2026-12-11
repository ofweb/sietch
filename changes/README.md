# Changelog entries

User-visible changes are recorded as individual files in this directory so
parallel pull requests never conflict on a single `CHANGELOG.md`.

## Naming

```text
<issue>-<slug>.<kind>.md
```

- `<issue>`: GitHub issue number (e.g. `12`).
- `<slug>`: short kebab-case summary (e.g. `rule-tests`).
- `<kind>`: one of `added`, `changed`, `fixed`, or `removed`.

## Content

Write one or two plain sentences describing the change from the user's point of
view, using the terms in [.workflow/context.md](../.workflow/context.md).

Example (`changes/10-explain-command.added.md`):

```markdown
Added `sietch explain <path>` to show every rule matching a path, the winning
rule, the final verdict, and the plans it routes to.
```
