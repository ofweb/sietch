Added `[[rule]]` config with `name`, `match`, `action`, `to`, `to_add`,
`to_remove`, `set` and `enabled`, read from `sietch.toml` and `conf.d/*.toml`.
Every problem is reported with its file and line. Added `sietch rules ls`,
`sietch rules mv`, `sietch rules enable` and `sietch rules disable`; edits
keep the file's comments and formatting.
