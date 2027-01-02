//! Evaluation semantics: last match wins, folders cover their contents,
//! routing, attributes, and pruning.

use std::collections::{BTreeMap, BTreeSet};

use proptest::prelude::*;
use sietch_rules::{
    Action, Coverage, Engine, EvalContext, FileKind, FileMeta, MatcherSpec, Outcome, RuleSpec,
    Verdict, ancestry,
};
use sietch_types::{PlanId, UnixTime};

const CTX: EvalContext = EvalContext {
    now: UnixTime::from_secs(1_000_000_000),
};

fn plans() -> Vec<PlanId> {
    vec![PlanId::new("drive").unwrap(), PlanId::new("b2").unwrap()]
}

fn engine(toml_rules: &str) -> Engine {
    #[derive(serde::Deserialize)]
    struct Doc {
        rule: Vec<RuleSpec>,
    }
    let doc: Doc = toml::from_str(toml_rules).unwrap();
    Engine::new(doc.rule, &plans(), "/home/u").unwrap()
}

/// Evaluates `path` the way the walk does: folder by folder from the root.
fn outcome(engine: &Engine, path: &str, kind: FileKind) -> Outcome {
    let parts = ancestry(path);
    let mut cov = Coverage::default();
    for dir in &parts[..parts.len() - 1] {
        cov = engine.cover(&cov, &FileMeta::bare(dir, FileKind::Dir), &CTX);
    }
    engine.outcome(&cov, &FileMeta::bare(path, kind), &CTX)
}

fn chain(path: &str, kind: FileKind) -> Vec<FileMeta<'_>> {
    let parts = ancestry(path);
    let last = parts.len() - 1;
    parts
        .into_iter()
        .enumerate()
        .map(|(i, p)| FileMeta::bare(p, if i == last { kind } else { FileKind::Dir }))
        .collect()
}

const DESIGN_RULES: &str = r#"
[[rule]]
name = "documents"
match = "glob:~/Documents/**"
action = "include"
to = ["drive", "b2"]

[[rule]]
name = "pictures"
match = "glob:~/Pictures/**/*.{jpg,heic}"
action = "include"
to = ["b2"]

[[rule]]
name = "build output"
match = "name:{target,node_modules}"
action = "exclude"

[[rule]]
name = "keep the release notes"
match = "glob:~/Documents/**/target/NOTES.md"
action = "include"

[[rule]]
name = "not to drive"
match = "glob:~/Documents/big/**"
to_remove = ["drive"]
"#;

#[test]
fn default_is_not_selected() {
    let e = engine(DESIGN_RULES);
    let o = outcome(&e, "/home/u/.cache/x", FileKind::File);
    assert_eq!(o.verdict, Verdict::NotSelected);
    assert_eq!(o.decided_by, None);
}

#[test]
fn include_routes_to_plans() {
    let e = engine(DESIGN_RULES);
    let o = outcome(&e, "/home/u/Documents/a.txt", FileKind::File);
    assert_eq!(o.verdict, Verdict::Included);
    assert_eq!(e.plan_ids(o.plans), plans());
    assert_eq!(e.rule_ref(o.decided_by.unwrap()).position, 1);
}

#[test]
fn excluded_folder_covers_its_contents() {
    let e = engine(DESIGN_RULES);
    let o = outcome(&e, "/home/u/Documents/p/target/debug/x.o", FileKind::File);
    assert_eq!(o.verdict, Verdict::Excluded);
    assert_eq!(e.rule_ref(o.decided_by.unwrap()).position, 3);
    assert!(o.plans.is_empty());
}

#[test]
fn later_rule_reincludes_inside_excluded_folder() {
    let e = engine(DESIGN_RULES);
    let o = outcome(&e, "/home/u/Documents/p/target/NOTES.md", FileKind::File);
    assert_eq!(o.verdict, Verdict::Included);
    assert_eq!(e.rule_ref(o.decided_by.unwrap()).position, 4);
    // Routing comes from the documents rule, since #4 sets no plans.
    assert_eq!(e.plan_ids(o.plans), plans());
}

#[test]
fn routing_only_rules_adjust_plans() {
    let e = engine(DESIGN_RULES);
    let o = outcome(&e, "/home/u/Documents/big/iso", FileKind::File);
    assert_eq!(o.verdict, Verdict::Included);
    assert_eq!(e.rule_ref(o.decided_by.unwrap()).position, 1);
    assert_eq!(e.plan_ids(o.plans), vec![PlanId::new("b2").unwrap()]);
}

#[test]
fn explain_lists_matches_in_order_with_ancestors() {
    let e = engine(DESIGN_RULES);
    let x = e.explain(
        &chain("/home/u/Documents/big/target/NOTES.md", FileKind::File),
        &CTX,
    );
    let positions: Vec<_> = x.matches.iter().map(|m| m.rule.position).collect();
    assert_eq!(positions, [1, 3, 4, 5]);
    assert_eq!(x.matches[0].via, None);
    assert_eq!(
        x.matches[1].via.as_deref(),
        Some("/home/u/Documents/big/target")
    );
    assert_eq!(x.verdict, Verdict::Included);
    assert_eq!(x.decided_by.unwrap().position, 4);
    let routes: Vec<_> = x
        .plans
        .iter()
        .map(|r| (r.plan.as_str(), r.by.position))
        .collect();
    assert_eq!(routes, [("b2", 1)]);
}

#[test]
fn explain_drops_routing_when_not_included() {
    let e = engine(DESIGN_RULES);
    let x = e.explain(
        &chain("/home/u/Documents/big/target/x", FileKind::File),
        &CTX,
    );
    assert_eq!(x.verdict, Verdict::Excluded);
    assert!(x.plans.is_empty());
}

#[test]
fn disabled_rules_keep_their_position_but_never_match() {
    let mut rules = vec![
        RuleSpec::new("glob:/data/**", Action::Include),
        RuleSpec::new("name:*.tmp", Action::Exclude),
    ];
    rules[1].enabled = false;
    let e = Engine::new(rules, &[], "/home/u").unwrap();
    let o = outcome(&e, "/data/x.tmp", FileKind::File);
    assert_eq!(o.verdict, Verdict::Included);
}

#[test]
fn validation_reports_every_problem() {
    let mut dup = RuleSpec::new("name:a", Action::Exclude);
    dup.name = Some("x".parse().unwrap());
    let mut routed_exclude = RuleSpec::new("name:b", Action::Exclude);
    routed_exclude.to = Some(vec![PlanId::new("drive").unwrap()]);
    let mut unknown_plan = RuleSpec::new("name:c", Action::Include);
    unknown_plan.to_add = vec![PlanId::new("nowhere").unwrap()];
    let mut does_nothing = RuleSpec::new("name:d", Action::Include);
    does_nothing.action = None;
    let rules = vec![
        dup.clone(),
        dup,
        routed_exclude,
        unknown_plan,
        RuleSpec::new("re:(", Action::Exclude),
        does_nothing,
    ];
    let errs = Engine::new(rules, &plans(), "/home/u").unwrap_err();
    let got: Vec<_> = errs.iter().map(|d| (d.rule, d.message.as_str())).collect();
    assert_eq!(got.len(), 5, "{got:?}");
    assert!(got[0].1.contains("already named"));
    assert_eq!(got[0].0, 1);
    assert!(got[1].1.contains("can't route"));
    assert!(got[2].1.contains("unknown plan `nowhere`"));
    assert!(got[3].1.contains("invalid matcher"));
    assert!(got[4].1.contains("does nothing"));
}

#[test]
fn excluded_folders_are_pruned_unless_a_later_include_reaches_inside() {
    let e = engine(DESIGN_RULES);
    let target = |path| {
        let parts = ancestry(path);
        let mut cov = Coverage::default();
        for dir in &parts {
            cov = e.cover(&cov, &FileMeta::bare(dir, FileKind::Dir), &CTX);
        }
        e.should_descend(path, &e.outcome_of(&cov))
    };
    // Rule #4 could re-include NOTES.md under any target in Documents.
    assert!(target("/home/u/Documents/p/target"));
    // Nothing later reaches into a target folder elsewhere.
    assert!(!target("/home/u/Pictures/p/target"));
    // Not selected, and no include reaches inside.
    assert!(!target("/home/u/.cache"));
    assert!(target("/home/u"));
}

#[test]
fn roots_come_from_include_globs() {
    let e = engine(DESIGN_RULES);
    let roots = e.roots();
    assert_eq!(roots.paths, ["/home/u/Documents", "/home/u/Pictures"]);
    assert!(roots.unscoped.is_empty());

    let e = Engine::new(
        vec![
            RuleSpec::new("glob:/data/**", Action::Include),
            RuleSpec::new("glob:/data/sub/**", Action::Include),
            RuleSpec::new("name:*.pdf", Action::Include),
        ],
        &[],
        "/home/u",
    )
    .unwrap();
    let roots = e.roots();
    assert_eq!(roots.paths, ["/data"]);
    assert_eq!(roots.unscoped[0].position, 3);
}

#[test]
fn not_sweeps_nothing_in_through_folders() {
    let spec = RuleSpec {
        matcher: MatcherSpec::All {
            all: vec![
                MatcherSpec::Expr("glob:~/Downloads/**".into()),
                MatcherSpec::Not {
                    not: Box::new(MatcherSpec::Expr("name:*.pdf".into())),
                },
            ],
        },
        ..RuleSpec::new("", Action::Exclude)
    };
    let e = Engine::new(
        vec![RuleSpec::new("glob:~/Downloads/**", Action::Include), spec],
        &[],
        "/home/u",
    )
    .unwrap();
    let pdf = outcome(&e, "/home/u/Downloads/sub/a.pdf", FileKind::File);
    let zip = outcome(&e, "/home/u/Downloads/sub/a.zip", FileKind::File);
    assert_eq!(pdf.verdict, Verdict::Included);
    assert_eq!(zip.verdict, Verdict::Excluded);
}

// ---- properties -----------------------------------------------------------

const NAMES: [&str; 4] = ["a", "b", "t", "c"];

fn matcher_strategy() -> impl Strategy<Value = MatcherSpec> {
    let leaf = prop_oneof![
        Just("glob:/r/a/**"),
        Just("glob:/r/*/t"),
        Just("glob:/r/**/c"),
        Just("glob:/r/b/t/**"),
        Just("glob:/r/a/b"),
        Just("glob:**/t"),
        Just("name:t"),
        Just("name:{a,c}"),
        Just(r"re:/b(/|$)"),
        Just("type:dir"),
        Just("type:file"),
    ]
    .prop_map(|s| MatcherSpec::Expr(s.to_owned()));
    leaf.prop_recursive(2, 6, 3, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 1..3).prop_map(|all| MatcherSpec::All { all }),
            prop::collection::vec(inner.clone(), 1..3).prop_map(|any| MatcherSpec::Any { any }),
            inner.prop_map(|m| MatcherSpec::Not { not: Box::new(m) }),
        ]
    })
}

fn rules_strategy() -> impl Strategy<Value = Vec<RuleSpec>> {
    prop::collection::vec((matcher_strategy(), any::<bool>(), 0u8..4), 1..7).prop_map(|rules| {
        rules
            .into_iter()
            .map(|(matcher, include, route)| {
                let action = if include {
                    Action::Include
                } else {
                    Action::Exclude
                };
                let mut spec = RuleSpec {
                    matcher,
                    ..RuleSpec::new("", action)
                };
                if include {
                    spec.to = match route {
                        0 => None,
                        1 => Some(vec![PlanId::new("drive").unwrap()]),
                        _ => Some(plans()),
                    };
                } else if route == 3 {
                    spec.action = None;
                    spec.to_remove = vec![PlanId::new("b2").unwrap()];
                }
                spec
            })
            .collect()
    })
}

/// Files below `/r`, as relative component lists.
fn tree_strategy() -> impl Strategy<Value = BTreeSet<String>> {
    prop::collection::btree_set(
        prop::collection::vec(prop::sample::select(NAMES.to_vec()), 1..5)
            .prop_map(|parts| format!("/r/{}", parts.join("/"))),
        1..25,
    )
}

/// Turns a set of paths into files (leaves) and folders (everything else).
fn tree(paths: &BTreeSet<String>) -> (BTreeMap<String, Vec<String>>, BTreeSet<String>) {
    let mut children: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut dirs = BTreeSet::new();
    for path in paths {
        let parts = ancestry(path);
        for pair in parts.windows(2) {
            dirs.insert(pair[0].to_owned());
            let list = children.entry(pair[0].to_owned()).or_default();
            if !list.iter().any(|c| c == pair[1]) {
                list.push(pair[1].to_owned());
            }
        }
    }
    // A path that is also a prefix of another one is a folder.
    let files = paths
        .iter()
        .filter(|p| !dirs.contains(*p))
        .cloned()
        .collect();
    (children, files)
}

fn pruned_walk(
    e: &Engine,
    children: &BTreeMap<String, Vec<String>>,
    files: &BTreeSet<String>,
    dir: &str,
    parent: &Coverage,
    out: &mut BTreeMap<String, Outcome>,
) {
    let cov = e.cover(parent, &FileMeta::bare(dir, FileKind::Dir), &CTX);
    if !e.should_descend(dir, &e.outcome_of(&cov)) {
        return;
    }
    for child in children.get(dir).into_iter().flatten() {
        if files.contains(child) {
            let o = e.outcome(&cov, &FileMeta::bare(child, FileKind::File), &CTX);
            out.insert(child.clone(), o);
        } else {
            pruned_walk(e, children, files, child, &cov, out);
        }
    }
}

proptest! {
    #[test]
    fn pruning_never_drops_an_included_file(rules in rules_strategy(), paths in tree_strategy()) {
        let e = Engine::new(rules, &plans(), "/home/u").unwrap();
        let (children, files) = tree(&paths);
        let mut walked = BTreeMap::new();
        pruned_walk(&e, &children, &files, "/", &Coverage::default(), &mut walked);

        for file in &files {
            let full = outcome(&e, file, FileKind::File);
            match walked.get(file) {
                Some(seen) => prop_assert_eq!(*seen, full),
                None => prop_assert_ne!(full.verdict, Verdict::Included, "{} was pruned", file),
            }
        }
    }

    #[test]
    fn explain_agrees_with_the_walk(rules in rules_strategy(), paths in tree_strategy()) {
        let e = Engine::new(rules, &plans(), "/home/u").unwrap();
        let (_, files) = tree(&paths);
        for file in &files {
            let full = outcome(&e, file, FileKind::File);
            let x = e.explain(&chain(file, FileKind::File), &CTX);
            prop_assert_eq!(x.verdict, full.verdict);
            prop_assert_eq!(
                x.decided_by.map(|r| r.position),
                full.decided_by.map(|i| i.get() + 1)
            );
            let routed: Vec<_> = x.plans.iter().map(|r| r.plan.clone()).collect();
            prop_assert_eq!(routed, e.plan_ids(full.plans));
        }
    }

    #[test]
    fn the_last_matching_rule_wins(
        rules in rules_strategy(),
        paths in tree_strategy(),
        include in any::<bool>(),
    ) {
        let mut rules = rules;
        let action = if include { Action::Include } else { Action::Exclude };
        rules.push(RuleSpec::new("glob:/r", action));
        let last = rules.len();
        let e = Engine::new(rules, &plans(), "/home/u").unwrap();
        let (_, files) = tree(&paths);
        for file in &files {
            let o = outcome(&e, file, FileKind::File);
            let expected = if include { Verdict::Included } else { Verdict::Excluded };
            prop_assert_eq!(o.verdict, expected);
            prop_assert_eq!(o.decided_by.map(|i| i.get() + 1), Some(last));
        }
    }
}

#[test]
fn splitting_a_drive_only_redirects_its_original_coverage() {
    let rules = engine(
        r#"
[[rule]]
match = "glob:/media/**"
action = "include"
to = ["drive"]
[[rule]]
match = "name:private"
action = "exclude"
[[rule]]
match = "name:unrouted"
to = []
[[rule]]
match = "path:/media/card"
if_routed_to = "drive"
to_remove = ["drive"]
to_add = ["b2"]
"#,
    );
    for (path, expected) in [
        ("/media/card/a.jpg", Some(1)),
        ("/media/card/private/a.jpg", None),
        ("/media/card/unrouted", None),
        ("/media/card2/a.jpg", Some(0)),
    ] {
        let picked = outcome(&rules, path, FileKind::File);
        let explained = rules.explain(&chain(path, FileKind::File), &CTX);
        assert_eq!(
            picked.plans.indices().collect::<Vec<_>>(),
            expected.into_iter().collect::<Vec<_>>()
        );
        assert_eq!(
            explained.plans.first().map(|p| p.plan.clone()),
            expected.map(|i| plans()[i].clone())
        );
    }
}
