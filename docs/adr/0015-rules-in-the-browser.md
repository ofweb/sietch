# 0015: Rules in the browser, saving through tests, and config history

- Status: accepted
- Date: 2026-12-07

## Context

M11 builds the Rules page. Editing rules there needs:
- answers while typing: is the rule valid, where does it sit, what does the
  edited config's list look like, which tests now fail;
- the files those rules would pick on this computer, which needs the disk;
- a save that can't break the rules' own tests;
- an undo.

DESIGN.md planned config history as a git repository in the config folder.
sietch has no git dependency, and the history only needs to go back, not
branch or merge.

## Decision

1. **The rule engine runs in the browser.**
   - `sietch-wasm` compiles the pure crates (`sietch-config`,
     `sietch-rules`) to `wasm32-unknown-unknown`. Its one call takes a JSON
     `EngineCall` and gives a JSON `EngineAnswer`:
     - `check` parses the config files and lists rules, plans, tests and
       problems;
     - `edit` applies one `RuleEdit` (move, enable, replace, insert,
       remove) to a file's text with `toml_edit`, keeping comments and
       formatting;
     - `validate` checks one rule against the plans.
   - Both types are in `sietch-proto`, so their TypeScript is generated.
   - The ABI is three exports and no imports: the page writes the request
     into a buffer from `sietch_input(len)`, calls `sietch_call()`, and
     reads `sietch_output()`. No wasm-bindgen, so no generated glue to keep
     in step.
   - `#[unsafe(no_mangle)]` trips the workspace's `unsafe_code = "deny"`.
     The three exports `#[expect]` it with a reason; nothing else is
     unsafe.
   - The build is `--profile wasm` (size-optimised, LTO, `panic = abort`):
     about 1.6 MB, 0.5 MB compressed. `pnpm build` builds it first.
2. **What touches the disk goes to the daemon, with the edits.**
   - `preview` and `explain` take the staged file texts. Those stand in for
     the files on disk. The answer is the tree, or the explanation, as the
     edited rules would have it.
   - They run off the daemon's core, since walking can take a while.
   - The CLI runs both locally, without a daemon. They still map to a
     daemon request, for the CLI-parity test.
3. **A save may not break a test.**
   - `config set` checks the rule tests before and after the edit.
   - It refuses when a test passed before and fails after. A test is the
     same test when it says the same thing; a line number is not enough.
   - A test that already failed doesn't block an unrelated save.
   - The UI runs the same check in the browser, so the review shows what
     would fail before trying.
4. **Config history is a folder of JSON files, not git.**
   - Each change sietch writes goes in `<config>/.history/<n>.json`, with:
     - when it was made;
     - a summary;
     - the files it wrote;
     - each file's text before, or that the file didn't exist.
   - This covers `config set`, `dest add|rm`, `plans add`, `join` and going
     back. A write that changes nothing isn't recorded.
   - The newest 200 changes are kept.
   - `sietch config history` lists the changes. `sietch config revert <n>`
     puts the files back as they were before change n, which undoes every
     change after it too.
   - Going back is itself a change, so it can be undone. It skips the test
     check: what it restores was saved before.
   - Hand edits aren't recorded. Going back over one overwrites it, and the
     review shows that.

## Consequences

- The page answers every keystroke locally. The daemon is asked only for
  the preview, after typing stops, and for the save.
- The browser and the daemon run the same code on edits, so the review
  shows exactly what the save will write.
- `.history` grows by one file per change, with whole file texts. Config
  files are small, and the cap bounds it.
- Without git, there is no diff between two arbitrary changes. The UI
  diffs a change's "before" against the current text when it needs to.
