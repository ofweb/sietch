# Rules

Rules decide which files are backed up, and which plans back them up. This
page describes every part of a rule, with an example. For the words used here
(plan, destination, ...), see [.workflow/context.md](../.workflow/context.md).

Every TOML example on this page is loaded and its `[[test]]` blocks are run
by `cargo test` (`crates/sietch-config/tests/docs.rs`), so the examples always
work. Examples that don't define plans use these two:

```toml
[destination.nas]
plugin   = "local"                     # a mounted network share
path     = "/mnt/nas/sietch"
password = "op://sietch/nas/password"

[destination.usb]
plugin   = "local"
path     = "/run/media/me/usb/sietch"
password = "op://sietch/usb/password"

[plan.nas-hourly]
destination = "nas"
schedule    = "hourly"

[plan.usb-daily]
destination = "usb"
schedule    = "daily 03:00"
```

## How rules work

1. **Nothing is backed up unless a rule includes it.**
2. **Rules are a list, and the last matching rule wins.** Write broad picks
   first and exceptions after them. Each rule has a position (`#1`, `#2`,
   ...), so there are no ties.
3. **A rule that matches a folder covers everything inside it.** A path's
   rules are those matching the path itself or any folder above it.
4. **A later rule can re-include something inside an excluded folder.**
5. **Folders that are out aren't looked into**, unless a later include rule
   could match something inside them. That keeps previews fast.

```toml
# 1. Broad picks.
[[rule]]
name   = "documents"
match  = "glob:~/Documents/**"
action = "include"
to     = ["nas-hourly", "usb-daily"]

# 2. Then exceptions.
[[rule]]
name   = "build output"
match  = "name:{target,node_modules}"
action = "exclude"

# 3. And exceptions to the exceptions.
[[rule]]
name   = "release notes"
match  = "glob:~/Documents/**/target/NOTES.md"
action = "include"

[[test]]
path   = "~/Documents/letter.odt"
expect = "include"
to     = ["nas-hourly", "usb-daily"]

[[test]]
path   = "~/Documents/app/target/debug/app"   # covered by the `target` folder
expect = "exclude"

[[test]]
path   = "~/Documents/app/target/NOTES.md"    # #3 comes after #2, so it wins
expect = "include"

[[test]]
path   = "~/Music/song.flac"                  # no rule includes it
expect = "exclude"
```

`sietch explain ~/Documents/app/target/NOTES.md` shows how that was decided:

```text
~/Documents/app/target/NOTES.md (file)

Matching rules, in order (the last one with an action wins):
  #   NAME           ACTION   VIA
  #1  documents      include
  #2  build output   exclude  folder ~/Documents/app/target
  #3  release notes  include

Verdict: in, decided by #3 release notes
Plans:   nas-hourly (#1 documents), usb-daily (#1 documents)
```

### Where the walk starts

`sietch preview` (and later every backup) starts from the folder before the
first wildcard of each include rule's glob: `~/Documents` for
`glob:~/Documents/**`, `~/Pictures` for `glob:~/Pictures/**/*.jpg`. An include
rule that can match anywhere, like `name:*.pdf`, only applies inside those
folders, or inside a path you give to `sietch preview`. An include rule with
`path:` also starts a walk at that exact file or folder.

## Where rules live

Rules are `[[rule]]` entries in `sietch.toml`, followed by those in
`conf.d/*.toml` in file-name order. Positions count across all files in that
order. The config folder is the first of:

- `--config <dir>`
- `$SIETCH_CONFIG_DIR`
- `$XDG_CONFIG_HOME/sietch`
- `~/.config/sietch`

Unknown fields are refused (`acton = "include"` is an error, not ignored), and
every problem is reported with its file and line:

```text
error: the config has problems:
  sietch.toml:16: rule #2 `build output`: invalid matcher `re:(`: unclosed group
  sietch.toml:21: rule #3: unknown plan `b2-nigthly`
```

## The parts of a rule

| Field | Required | What it does |
|---|---|---|
| [`name`](#name) | no | A name for the UI, `explain` and `preview`. |
| [`match`](#match) | yes | Which paths the rule matches. |
| [`action`](#action) | no | `include` or `exclude`. |
| [`to`](#to) | no | The plans included paths go to. |
| [`to_add`](#to_add) | no | Plans to add to the list. |
| [`to_remove`](#to_remove) | no | Plans to take off the list. |
| [`if_routed_to`](#if_routed_to) | no | Only adjust paths already routed to this plan. |
| [`enabled`](#enabled) | no | `false` turns the rule off without moving it. |

### `name`

Any text, unique among the rules. Optional, but every message and preview line
is easier to read with it, and commands accept it instead of a position
(`sietch rules mv "build output" --up`).

```toml
[[rule]]
name   = "photos"
match  = "glob:~/Pictures/**"
action = "include"
to     = ["usb-daily"]

[[test]]
path   = "~/Pictures/2024/beach.jpg"
expect = "include"
```

### `match`

Which paths the rule matches: a [matcher](#matchers). Required.

```toml
[[rule]]
match  = "glob:~/Documents/**"
action = "include"
to     = ["nas-hourly"]

[[test]]
path   = "~/Documents/a.txt"
expect = "include"
```

### `action`

- `include`: back it up.
- `exclude`: leave it out.

The last matching rule *with an action* decides. A rule without an action only
changes which plans a path goes to (see [`to_remove`](#to_remove)).

```toml
[[rule]]
name   = "home"
match  = "glob:~/**"
action = "include"
to     = ["usb-daily"]

[[rule]]
name   = "caches"
match  = "glob:~/.cache"
action = "exclude"

[[test]]
path   = "~/.cache/fonts/x"
expect = "exclude"
```

### `to`

The plans that included paths go to. It replaces the list set by earlier
matching rules. Only for include rules, or rules without an action; an exclude
rule can't route.

A path that is included but whose rules name no plan goes nowhere; `explain`
and `preview` say "no plan".

```toml
[[rule]]
name   = "documents"
match  = "glob:~/Documents/**"
action = "include"
to     = ["nas-hourly", "usb-daily"]

[[rule]]
name   = "scans only to the USB disk"
match  = "glob:~/Documents/scans/**"
to     = ["usb-daily"]                 # replaces the list from #1

[[test]]
path   = "~/Documents/scans/passport.pdf"
expect = "include"
to     = ["usb-daily"]
```

### `to_add`

Plans added to the list set by earlier rules, instead of replacing it.

```toml
[[rule]]
name   = "documents"
match  = "glob:~/Documents/**"
action = "include"
to     = ["usb-daily"]

[[rule]]
name   = "taxes hourly too"
match  = "glob:~/Documents/taxes/**"
to_add = ["nas-hourly"]

[[test]]
path   = "~/Documents/taxes/2026.pdf"
expect = "include"
to     = ["usb-daily", "nas-hourly"]
```

### `to_remove`

Plans taken off the list. A common use: keep big files off a plan with little
space.

```toml
[[rule]]
name   = "documents"
match  = "glob:~/Documents/**"
action = "include"
to     = ["nas-hourly", "usb-daily"]

[[rule]]
name      = "disk images only to the USB disk"
match     = "name:*.{iso,img,qcow2}"
to_remove = ["nas-hourly"]

[[test]]
path   = "~/Documents/vm/debian.iso"
expect = "include"
to     = ["usb-daily"]
```

### `if_routed_to`

A routing rule can require that the named plan is already in the list at
this point in rule order. This lets a drive split move only the original
plan’s paths. A rule with this condition cannot set an `action`.

```toml
[[rule]]
match = "path:/media/Camera"
action = "include"
to = ["nas-hourly"]

[[rule]]
match = "path:/media/Camera"
if_routed_to = "nas-hourly"
to_remove = ["nas-hourly"]
to_add = ["usb-daily"]

[[test]]
path = "/media/Camera/holiday.jpg"
expect = "include"
to = ["usb-daily"]
```

### `enabled`

`enabled = false` turns a rule off. It keeps its position, so the numbers of
the other rules don't change. `sietch rules disable <rule>` and `sietch rules
enable <rule>` set it for you.

```toml
[[rule]]
name   = "documents"
match  = "glob:~/Documents/**"
action = "include"
to     = ["nas-hourly"]

[[rule]]
name    = "drafts (off for now)"
match   = "glob:~/Documents/drafts/**"
action  = "exclude"
enabled = false

[[test]]
path   = "~/Documents/drafts/idea.md"
expect = "include"
```

## Matchers

A matcher is a string (`"glob:~/Documents/**"`, `"size>4G"`, ...) or a table
that combines matchers (`{ all = [...] }`, `{ any = [...] }`, `{ not = ... }`).

| Matcher | Matches | Folders? |
|---|---|---|
| [`path:`](#path) | the literal absolute path, including any wildcard characters | yes |
| [`glob:`](#glob) | the absolute path, with wildcards | yes |
| [`re:`](#re) | the absolute path, with a regular expression | yes |
| [`name:`](#name-1) | the last part of the path, with wildcards | yes |
| [`size>`, `size<`](#size-size) | the file size | no |
| [`older:`, `newer:`](#older-newer) | when the file last changed | no |
| [`type:`](#type) | file, folder or symlink | yes |
| [`marker:`](#marker) | a folder that contains a given file | only folders |
| [`gitignored`](#gitignored) | paths a `.gitignore` ignores | yes |
| [`all`](#all) | all of its matchers match | — |
| [`any`](#any) | at least one of its matchers matches | — |
| [`not`](#not) | its matcher doesn't match | never |

"Folders? no" means the matcher never matches a folder, only what's in it, one
path at a time. A folder's size and age say little about its files, so
otherwise `size<1M` or `older:30d` would sweep in whole folders through rule 3
above.

### `path:`

Use a normalized absolute path or a path starting with `~/`. A directory
match is inherited by its children. For one regular file, add the type
condition so a future directory with the same name cannot match it.

```toml
[[rule]]
match = { all = ["path:~/Travel/[final].pdf", "type:file"] }
action = "include"
to = ["nas-hourly"]

[[test]]
path = "~/Travel/[final].pdf"
expect = "include"
to = ["nas-hourly"]
```

### `glob:`

A pattern for the absolute path.

- Starts with `/`, `~/` or `**`. `~` is your home folder.
- `*` matches within one folder name, `**` across folders, `?` one character,
  `[abc]` one of a set, `{jpg,png}` one of a list.
- Without wildcards it names one path: `glob:~/Documents` matches that folder,
  and so covers everything in it.
- `glob:~/Documents/**` matches everything *inside* `~/Documents`, but not the
  folder itself.

```toml
[[rule]]
name   = "photos"
match  = "glob:~/Pictures/**/*.{jpg,jpeg,heic}"
action = "include"
to     = ["usb-daily"]

[[rule]]
name   = "dotfiles"
match  = "glob:~/.config/nvim"
action = "include"
to     = ["nas-hourly"]

[[test]]
path   = "~/Pictures/2024/summer/beach.heic"
expect = "include"

[[test]]
path   = "~/Pictures/2024/edit.psd"
expect = "exclude"

[[test]]
path   = "~/.config/nvim/init.lua"
expect = "include"
```

### `re:`

A [Rust regular expression](https://docs.rs/regex/latest/regex/#syntax)
searched for anywhere in the absolute path. Anchor it with `^` and `$` to
match the whole path. Use it when a glob can't say it; globs are easier to
read and let the walk skip folders.

```toml
[[rule]]
name   = "home"
match  = "glob:~/**"
action = "include"
to     = ["usb-daily"]

[[rule]]
name   = "python and node leftovers"
match  = 're:/(__pycache__|\.venv|node_modules)(/|$)'
action = "exclude"

[[test]]
path   = "~/code/app/.venv/lib/site.py"
expect = "exclude"

[[test]]
path   = "~/code/app/venv.md"
expect = "include"
```

Use single quotes in TOML for regular expressions, so backslashes stay as
they are.

### `name:`

A pattern for the last part of the path (a file or folder name), with the same
wildcards as `glob:`. It can't contain `/`.

```toml
[[rule]]
name   = "home"
match  = "glob:~/**"
action = "include"
to     = ["usb-daily"]

[[rule]]
name   = "editor leftovers"
match  = "name:{*.swp,*~,.DS_Store}"
action = "exclude"

[[test]]
path   = "~/notes/todo.md.swp"
expect = "exclude"
```

### `size>`, `size<`

The file size, in binary units as restic uses: `512`, `10K`, `500M`, `4G`,
`1.5T` (`1K` = 1024 bytes; `KB`, `KiB` and lowercase work too). Never matches a
folder.

```toml
[[rule]]
name   = "home"
match  = "glob:~/**"
action = "include"
to     = ["nas-hourly", "usb-daily"]

[[rule]]
name      = "big files only to the USB disk"
match     = "size>1G"
to_remove = ["nas-hourly"]

[[test]]
path   = "~/Videos/talk.mkv"
size   = "3G"
expect = "include"
to     = ["usb-daily"]

[[test]]
path   = "~/Videos/clip.mp4"
size   = "20M"
expect = "include"
to     = ["nas-hourly", "usb-daily"]
```

### `older:`, `newer:`

When the file last changed, compared with now: `older:30d` matches files that
haven't changed for 30 days, `newer:12h` files changed in the last 12 hours.
Units: `s`, `m`, `h`, `d`, `w`, `y` (365 days). Never matches a folder.

```toml
[[rule]]
name   = "downloads"
match  = "glob:~/Downloads/**"
action = "include"
to     = ["nas-hourly"]

[[rule]]
name   = "old downloads"
match  = { all = ["glob:~/Downloads/**", "older:30d"] }
action = "exclude"

[[test]]
path   = "~/Downloads/invoice.pdf"
age    = "2d"
expect = "include"

[[test]]
path   = "~/Downloads/installer.dmg"
age    = "90d"
expect = "exclude"
```

### `type:`

`type:file`, `type:dir` or `type:symlink`. Sockets, pipes and devices count as
files. Symlinks are never followed: a symlink is backed up as a link.

```toml
[[rule]]
name   = "home"
match  = "glob:~/**"
action = "include"
to     = ["usb-daily"]

[[rule]]
name   = "no symlinks"
match  = "type:symlink"
action = "exclude"

[[test]]
path   = "~/bin/python"
kind   = "symlink"
expect = "exclude"
```

### `marker:`

A folder that contains a file (or folder) with this name. Because a rule that
matches a folder covers everything in it, this leaves out whole folders that
are marked.

- `marker:CACHEDIR.TAG` is the [standard tag](https://bford.info/cachedir/)
  that caches put in their folders.
- `marker:.nobackup` is a common convention for "skip this folder".
- `marker:.git` matches every git repository (including worktrees and
  submodules, where `.git` is a file).

```toml
[[rule]]
name   = "home"
match  = "glob:~/**"
action = "include"
to     = ["usb-daily"]

[[rule]]
name   = "marked folders"
match  = { any = ["marker:CACHEDIR.TAG", "marker:.nobackup"] }
action = "exclude"

[[rule]]
name   = "git repositories"
match  = "marker:.git"
action = "exclude"

[[test]]
path    = "~/code/app/"
markers = [".git"]
expect  = "exclude"

[[test]]
path    = "~/.local/share/thumbnails/"
markers = ["CACHEDIR.TAG"]
expect  = "exclude"
```

### `gitignored`

Paths that a `.gitignore` file in their folder or a folder above them ignores,
read with git's rules (`!` re-includes, a trailing `/` means folders only).

Careful: git-ignored doesn't only mean build output. `.env` files, local
databases and notes are often git-ignored too, and they exist nowhere but on
this machine. Re-include them after excluding the rest.

Differences from git: `.gitignore` files count even outside a git repository,
and `.git/info/exclude` and your global git ignore file aren't read.

```toml
[[rule]]
name   = "code"
match  = "glob:~/code/**"
action = "include"
to     = ["nas-hourly"]

[[rule]]
name   = "ignored by git"
match  = "gitignored"
action = "exclude"

[[rule]]
name   = "but keep secrets and local data"
match  = "name:{.env,.env.*,*.sqlite}"
action = "include"

[[test]]
path       = "~/code/app/dist/app.js"
gitignored = true
expect     = "exclude"

[[test]]
path       = "~/code/app/.env"
gitignored = true
expect     = "include"
```

### `all`

Matches when every matcher in the list matches. At least one matcher.

```toml
[[rule]]
name   = "home"
match  = "glob:~/**"
action = "include"
to     = ["usb-daily"]

[[rule]]
name   = "big old videos"
match  = { all = ["name:*.{mkv,mp4}", "size>2G", "older:1y"] }
action = "exclude"

[[test]]
path   = "~/Videos/2019/holiday.mkv"
size   = "5G"
age    = "3y"
expect = "exclude"

[[test]]
path   = "~/Videos/2026/holiday.mkv"
size   = "5G"
age    = "2w"
expect = "include"
```

### `any`

Matches when at least one matcher in the list matches. At least one matcher.

```toml
[[rule]]
name   = "home"
match  = "glob:~/**"
action = "include"
to     = ["usb-daily"]

[[rule]]
name   = "huge or marked"
match  = { any = ["size>4G", "marker:.nobackup"] }
action = "exclude"

[[test]]
path   = "~/Videos/raw.mov"
size   = "12G"
expect = "exclude"
```

### `not`

Matches when its matcher doesn't. It never matches a folder: folders inside
are judged one file at a time, so a `not` can't sweep in a whole folder by
accident. Use it inside `all` for "everything here except ...".

```toml
[[rule]]
name   = "downloads"
match  = "glob:~/Downloads/**"
action = "include"
to     = ["nas-hourly"]

[[rule]]
name   = "only keep pdfs from downloads"
match  = { all = ["glob:~/Downloads/**", { not = "name:*.pdf" }] }
action = "exclude"

[[test]]
path   = "~/Downloads/receipts/march.pdf"
expect = "include"

[[test]]
path   = "~/Downloads/receipts/march.zip"
expect = "exclude"
```

## Rule tests

`[[test]]` blocks pin down what must happen to a path, so a rule edit can't
quietly drop files. `sietch rules test` runs them and exits with an error if
one fails. `sietch rules mv`, `enable` and `disable` refuse a change that
makes a passing test fail.

A test describes its path instead of reading it from disk, so it works for
paths that don't exist yet. The folders above it are plain folders with
nothing else known about them.

| Field | Required | What it does |
|---|---|---|
| `name` | no | Shown in results. |
| `path` | yes | Absolute or `~/` path. A trailing `/` makes it a folder. |
| `expect` | yes | `include`, or `exclude` (out, or not selected by any rule). |
| `to` | no | The exact plans it must go to, in any order. Only with `include`. |
| `kind` | no | `file`, `dir` or `symlink`. Default: `file`, or `dir` with a trailing `/`. |
| `size` | no | For `size>` and `size<`, like `5G`. |
| `age` | no | For `older:` and `newer:`: how long ago it changed, like `40d`. |
| `markers` | no | For `marker:`: files the folder contains. Folders only. |
| `gitignored` | no | For `gitignored`: `true` if a `.gitignore` ignores it. |

```toml
[[rule]]
name   = "documents"
match  = "glob:~/Documents/**"
action = "include"
to     = ["nas-hourly", "usb-daily"]

[[test]]
name   = "documents go to both plans"
path   = "~/Documents/letters/a.odt"
expect = "include"
to     = ["nas-hourly", "usb-daily"]
```

```text
pass  test #1 `documents go to both plans`  ~/Documents/letters/a.odt (sietch.toml:12)

1 test: 1 passed, 0 failed.
```

## Commands

| Command | What it does |
|---|---|
| `sietch rules ls [--json]` | The rules in order, with their file and line. |
| `sietch rules mv <rule> <position>` | Move a rule. Also `--up`, `--down`, `--top`, `--bottom`. A rule moves only within its own file. |
| `sietch rules enable <rule>`, `disable <rule>` | Turn a rule on or off. |
| `sietch rules test [--json]` | Run the `[[test]]` blocks. |
| `sietch explain <path> [--json]` | Every rule matching a path, the one that decided, and the plans. The path doesn't have to exist. |
| `sietch preview [<path>...] [--plan <plan>] [--depth <n>] [--json]` | The rules applied to your files, as a tree with totals per plan. |

`<rule>` is a position (`6` or `#6`) or a name. Edits keep your comments and
formatting, and are checked against the whole config before they're saved.

## Grammar

```text
rule     = [ name ] match [ action ] [ to ] [ to_add ] [ to_remove ] [ enabled ]
action   = "include" | "exclude"
to, to_add, to_remove = [ plan, ... ]

matcher  = expr
         | { all = [ matcher, ... ] }
         | { any = [ matcher, ... ] }
         | { not = matcher }
expr     = "glob:" path-pattern          ; starts with "/", "~/" or "**"
         | "re:" regex
         | "name:" name-pattern          ; no "/"
         | "size>" size | "size<" size
         | "older:" age | "newer:" age
         | "type:" ( "file" | "dir" | "symlink" )
         | "marker:" file-name
         | "gitignored"
size     = digits [ "." digits ] [ unit ]       ; unit: K, M, G, T (1K = 1024)
age      = digits ( "s" | "m" | "h" | "d" | "w" | "y" )
```

And what the grammar can't say:

- `name` is unique.
- An exclude rule has no `to`, `to_add` or `to_remove`.
- A rule without an `action` has at least one of `to`, `to_add`, `to_remove`.
- Every plan named exists.
- At most 64 plans and 64 different `marker:` names.
