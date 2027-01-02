//! The walk over a real temporary folder.
//!
//! Not on Windows yet: the walk takes `/`-separated paths, and converting
//! Windows paths comes with macOS and Windows support (ADR 0007, M13).
#![cfg(not(windows))]

use std::fs;
use std::path::{Path, PathBuf};

use sietch_rules::{Engine, EvalContext, PreviewNode, RuleSpec, State, Verdict};
use sietch_types::{PlanId, UnixTime};
use sietch_walk::Walker;

struct TempTree(PathBuf);

impl TempTree {
    fn new(name: &str, files: &[&str]) -> Self {
        let root = std::env::temp_dir().join(format!("sietch-walk-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for file in files {
            let path = root.join(file);
            if let Some(dir) = file.strip_suffix('/') {
                fs::create_dir_all(root.join(dir)).unwrap();
                continue;
            }
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, file.as_bytes()).unwrap();
        }
        Self(root)
    }

    fn path(&self) -> String {
        self.0.to_str().unwrap().to_owned()
    }
}

impl Drop for TempTree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn engine(root: &str, rules: &str) -> Engine {
    #[derive(serde::Deserialize)]
    struct Doc {
        rule: Vec<RuleSpec>,
    }
    let rules = rules.replace("ROOT", root);
    let doc: Doc = toml::from_str(&rules).unwrap();
    Engine::new(
        doc.rule,
        &[PlanId::new("drive").unwrap(), PlanId::new("b2").unwrap()],
        "/home/nobody",
    )
    .unwrap()
}

const NOW: EvalContext = EvalContext {
    now: UnixTime::from_secs(i64::MAX / 2),
};

fn find<'a>(node: &'a PreviewNode, path: &str) -> &'a PreviewNode {
    path.split('/').fold(node, |node, name| {
        node.children
            .iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("no {name} in {}", node.name))
    })
}

const RULES: &str = r#"
[[rule]]
name = "everything"
match = "glob:ROOT/**"
action = "include"
to = ["drive", "b2"]

[[rule]]
name = "build output"
match = "name:target"
action = "exclude"

[[rule]]
name = "marked"
match = "marker:.nobackup"
action = "exclude"

[[rule]]
name = "ignored"
match = "gitignored"
action = "exclude"

[[rule]]
name = "keep notes"
match = "glob:ROOT/p/target/NOTES.md"
action = "include"

[[rule]]
name = "big ones to b2 only"
match = "name:*.iso"
to_remove = ["drive"]
"#;

#[test]
fn walks_prunes_and_totals() {
    let tree = TempTree::new(
        "main",
        &[
            "docs/a.txt",
            "docs/b.txt",
            "p/src/main.rs",
            "p/target/debug/x.o",
            "p/target/NOTES.md",
            "q/target/y.o",
            "cache/.nobackup",
            "cache/blob",
            "repo/.gitignore",
            "repo/keep.rs",
            "repo/out.log",
            "disk.iso",
            "empty/",
        ],
    );
    fs::write(tree.0.join("repo/.gitignore"), "*.log\n").unwrap();
    let root = tree.path();
    let e = engine(&root, RULES);
    let preview = Walker::new(&e, NOW, None).preview(std::slice::from_ref(&root));
    let (path, top) = &preview.roots[0];
    assert_eq!(path, &root);
    assert_eq!(top.state(), State::Partly);

    let docs = find(top, "docs");
    assert!(docs.collapsed());
    assert_eq!(docs.state(), State::In);
    assert_eq!(docs.included.files, 2);

    // A later rule reaches into p/target, so it is walked; q/target isn't.
    let p_target = find(top, "p/target");
    assert!(!p_target.not_walked);
    assert_eq!(p_target.state(), State::Partly);
    assert_eq!(find(top, "p/target/NOTES.md").state(), State::In);
    // q holds only a pruned target, so it collapses into one node.
    let q = find(top, "q");
    assert!(q.collapsed());
    assert_eq!(q.state(), State::Out);
    assert_eq!(q.uniform().unwrap().verdict, Verdict::Excluded);

    assert!(find(top, "cache").not_walked);
    assert_eq!(find(top, "repo/out.log").state(), State::Out);
    assert_eq!(find(top, "repo/keep.rs").state(), State::In);

    // disk.iso goes to b2 only.
    let totals: Vec<_> = preview
        .plans
        .iter()
        .map(|p| (p.plan.as_str(), p.totals.files))
        .collect();
    // In: docs/a, docs/b, p/src/main.rs, p/target/NOTES.md, repo/.gitignore,
    // repo/keep.rs, disk.iso.
    assert_eq!(preview.included.files, 7);
    assert_eq!(totals, [("drive", 6), ("b2", 7)]);
    assert_eq!(preview.errors, 0);
}

#[test]
fn plan_view_and_missing_roots() {
    let tree = TempTree::new("plan", &["a.txt", "disk.iso"]);
    let root = tree.path();
    let e = engine(&root, RULES);
    let preview = Walker::new(&e, NOW, Some(0)).preview(std::slice::from_ref(&root));
    let top = &preview.roots[0].1;
    assert_eq!(find(top, "disk.iso").state(), State::NotSelected);
    assert_eq!(preview.plans.len(), 1);
    assert_eq!(preview.plans[0].totals.files, 1);

    let missing = format!("{root}/nope");
    let preview = Walker::new(&e, NOW, None).preview(&[missing]);
    assert_eq!(preview.errors, 1);
}

#[test]
fn chain_describes_ancestors_and_missing_paths() {
    let tree = TempTree::new("chain", &["cache/.nobackup", "cache/x"]);
    let root = tree.path();
    let e = engine(&root, RULES);
    let walker = Walker::new(&e, NOW, None);

    let chain = walker.chain(&format!("{root}/cache/x"));
    assert_eq!(chain.first().unwrap().path, "/");
    let metas: Vec<_> = chain.iter().map(|i| i.meta()).collect();
    let x = e.explain(&metas, &NOW);
    assert_eq!(x.verdict, Verdict::Excluded);
    assert_eq!(x.decided_by.unwrap().position, 3);
    assert_eq!(
        x.matches[1].via.as_deref(),
        Some(format!("{root}/cache").as_str())
    );

    let chain = walker.chain(&format!("{root}/new/file.txt"));
    assert!(!chain.last().unwrap().exists);
    assert!(Path::new(&root).exists());
}

#[test]
fn selection_skips_unrelated_roots_but_keeps_separate_routes() {
    let tree = TempTree::new("routes", &["docs/note", "shared/photo"]);
    let root = tree.path();
    let e = engine(
        &root,
        r#"
[[rule]]
match = "glob:ROOT/docs/**"
action = "include"
to = ["drive"]
[[rule]]
match = "glob:ROOT/missing/**"
action = "include"
to = ["b2"]
[[rule]]
match = "glob:ROOT/shared/**"
action = "include"
to = ["b2"]
[[rule]]
match = "glob:ROOT/shared/photo"
to_add = ["drive"]
"#,
    );
    let walker = Walker::new(&e, NOW, None);
    let roots = e.roots().paths;
    let drive = walker.select(&roots, 0);
    assert!(drive.unreadable.is_empty());
    assert!(drive.paths.contains(&format!("{root}/shared/photo")));
    let b2 = walker.select(&roots, 1);
    assert_eq!(b2.unreadable[0].0, format!("{root}/missing"));
}

#[cfg(unix)]
#[test]
fn invalid_names_are_reported_without_aliasing_a_valid_name() {
    use std::os::unix::ffi::OsStrExt;

    let tree = TempTree::new("invalid-name", &["bad-\u{fffd}"]);
    fs::write(
        tree.0.join(std::ffi::OsStr::from_bytes(b"bad-\xff")),
        b"other",
    )
    .unwrap();
    let root = tree.path();
    let e = engine(&root, RULES);
    let walker = Walker::new(&e, NOW, None);
    let roots = e.roots().paths;
    let selection = walker.select(&roots, 0);
    assert_eq!(selection.paths, [format!("{root}/bad-\u{fffd}")]);
    assert_eq!(selection.unreadable.len(), 1);
    assert!(selection.unreadable[0].1.contains("UTF-8"));
    assert_eq!(walker.preview(&roots).errors, 1);
}

#[test]
fn select_lists_exactly_what_goes_to_a_plan() {
    let tree = TempTree::new(
        "select",
        &[
            "docs/a.txt",
            "docs/[draft] *final*?.txt",
            "p/src/main.rs",
            "p/target/debug/x.o",
            "p/target/NOTES.md",
            "cache/.nobackup",
            "cache/blob",
            "disk.iso",
            "empty/",
        ],
    );
    let root = tree.path();
    let e = engine(&root, RULES);
    let walker = Walker::new(&e, NOW, None);

    let mut drive = walker.select(std::slice::from_ref(&root), 0);
    drive.paths.sort();
    let relative: Vec<_> = drive
        .paths
        .iter()
        .map(|p| p.strip_prefix(&root).unwrap())
        .collect();
    // p/target is out, but the note inside it is back in; it reaches the
    // snapshot through its folder, which the backup adds as an ancestor (as
    // it does the root, which `ROOT/**` doesn't match itself).
    assert_eq!(
        relative,
        [
            "/docs",
            "/docs/[draft] *final*?.txt",
            "/docs/a.txt",
            "/empty",
            "/p",
            "/p/src",
            "/p/src/main.rs",
            "/p/target/NOTES.md",
        ]
    );
    assert_eq!(drive.roots, std::slice::from_ref(&root));
    assert!(drive.unreadable.is_empty());

    let b2 = walker.select(std::slice::from_ref(&root), 1);
    assert!(b2.paths.contains(&format!("{root}/disk.iso")));

    let missing = format!("{root}/nope");
    let gone = walker.select(std::slice::from_ref(&missing), 0);
    assert!(gone.roots.is_empty() && gone.paths.is_empty());
    assert_eq!(gone.unreadable[0].0, missing);
}
