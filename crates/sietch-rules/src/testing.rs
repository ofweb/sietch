//! Rule tests: `[[test]]` blocks that pin down what happens to a path, so
//! rule edits can't silently drop files.
//!
//! A test describes its path instead of reading it from disk (it may not
//! exist, and tests run in the browser too). Its ancestors are folders with
//! nothing known about them.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use sietch_types::{Age, ByteSize, PlanId};

use crate::engine::{Engine, Explanation, Verdict};
use crate::meta::{EvalContext, FileKind, FileMeta, MarkerSet, ancestry, expand_home, normalize};

/// What a test expects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Expect {
    /// Included.
    Include,
    /// Not included: excluded, or not selected by any rule.
    Exclude,
}

/// One `[[test]]` entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Absolute or `~/` path. A trailing `/` makes it a folder.
    pub path: String,
    pub expect: Expect,
    /// The exact plans it must go to (only with `expect = "include"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Vec<PlanId>>,
    /// `file`, `dir` or `symlink` [default: `file`, or `dir` with a trailing
    /// `/`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<FileKind>,
    /// Size, like `5G`, for `size>` and `size<` rules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    /// How long ago it changed, like `40d`, for `older:` and `newer:` rules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age: Option<String>,
    /// Marker files the folder contains, for `marker:` rules.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<String>,
    /// Whether a `.gitignore` ignores it, for `gitignored` rules.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gitignored: bool,
}

/// A test checked against the config, ready to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleTest {
    pub spec: TestSpec,
    path: String,
    kind: FileKind,
    size: ByteSize,
    age: Option<Age>,
}

impl RuleTest {
    /// Checks a test against the plans that exist. `home` replaces `~`.
    pub fn new(spec: TestSpec, plans: &[PlanId], home: &str) -> Result<Self, Vec<String>> {
        let mut problems = Vec::new();
        let expanded = expand_home(&spec.path, home);
        let path = normalize(&expanded).unwrap_or_else(|| {
            problems.push(format!("path `{}` must start with `/` or `~/`", spec.path));
            String::new()
        });
        let kind = spec.kind.unwrap_or(if spec.path.ends_with('/') {
            FileKind::Dir
        } else {
            FileKind::File
        });
        let size = match spec.size.as_deref().map(str::parse::<ByteSize>) {
            None => ByteSize::ZERO,
            Some(Ok(size)) => size,
            Some(Err(err)) => {
                problems.push(err.to_string());
                ByteSize::ZERO
            }
        };
        let age = match spec.age.as_deref().map(str::parse::<Age>) {
            None => None,
            Some(Ok(age)) => Some(age),
            Some(Err(err)) => {
                problems.push(err.to_string());
                None
            }
        };
        if let Some(to) = &spec.to {
            if spec.expect == Expect::Exclude {
                problems.push("`to` only goes with `expect = \"include\"`".to_owned());
            }
            for plan in to {
                if !plans.contains(plan) {
                    problems.push(format!("unknown plan `{plan}`"));
                }
            }
        }
        if !spec.markers.is_empty() && kind != FileKind::Dir {
            problems.push("`markers` only applies to a folder (`kind = \"dir\"`)".to_owned());
        }
        if problems.is_empty() {
            Ok(Self {
                spec,
                path,
                kind,
                size,
                age,
            })
        } else {
            Err(problems)
        }
    }

    /// Runs the test against `engine`.
    pub fn run(&self, engine: &Engine, ctx: &EvalContext) -> TestOutcome {
        let mut markers = MarkerSet::EMPTY;
        for (idx, marker) in engine.markers().iter().enumerate() {
            if self.spec.markers.contains(marker) {
                markers.insert(idx);
            }
        }
        let parts = ancestry(&self.path);
        let last = parts.len() - 1;
        let chain: Vec<FileMeta<'_>> = parts
            .into_iter()
            .enumerate()
            .map(|(idx, part)| {
                if idx < last {
                    return FileMeta::bare(part, FileKind::Dir);
                }
                FileMeta {
                    path: part,
                    kind: self.kind,
                    size: self.size,
                    mtime: self.age.map(|age| ctx.now.minus(age)),
                    markers,
                    gitignored: self.spec.gitignored,
                }
            })
            .collect();
        let explanation = engine.explain(&chain, ctx);

        let included = explanation.verdict == Verdict::Included;
        let mut problems = Vec::new();
        match self.spec.expect {
            Expect::Include if !included => problems.push(format!(
                "expected it in, but it is {}",
                describe(&explanation)
            )),
            Expect::Exclude if included => problems.push(format!(
                "expected it out, but it is {}",
                describe(&explanation)
            )),
            _ => {}
        }
        if let (Some(want), true) = (&self.spec.to, included) {
            let want: BTreeSet<&PlanId> = want.iter().collect();
            let got: BTreeSet<&PlanId> = explanation.plans.iter().map(|r| &r.plan).collect();
            if want != got {
                problems.push(format!(
                    "expected plans [{}], but it goes to [{}]",
                    join(want),
                    join(got)
                ));
            }
        }
        TestOutcome {
            passed: problems.is_empty(),
            problems,
            explanation,
        }
    }
}

fn join(plans: BTreeSet<&PlanId>) -> String {
    plans
        .into_iter()
        .map(PlanId::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

fn describe(x: &Explanation) -> String {
    match &x.decided_by {
        Some(by) => format!("{} (decided by {by})", x.verdict.label()),
        None => "not selected (no rule includes it)".to_owned(),
    }
}

/// The result of one test.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct TestOutcome {
    pub passed: bool,
    /// What didn't match, for a failed test.
    pub problems: Vec<String>,
    pub explanation: Explanation,
}

#[cfg(test)]
mod tests {
    use sietch_types::UnixTime;

    use super::*;
    use crate::rule::{Action, RuleSpec};

    const CTX: EvalContext = EvalContext {
        now: UnixTime::from_secs(1_000_000_000),
    };

    fn plans() -> Vec<PlanId> {
        vec![PlanId::new("drive").unwrap(), PlanId::new("b2").unwrap()]
    }

    fn engine() -> Engine {
        let mut docs = RuleSpec::new("glob:~/Documents/**", Action::Include);
        docs.to = Some(plans());
        let mut no_drive = RuleSpec::new("name:*.iso", Action::Include);
        no_drive.action = None;
        no_drive.to_remove = vec![PlanId::new("drive").unwrap()];
        Engine::new(
            vec![
                docs,
                RuleSpec::new("marker:.nobackup", Action::Exclude),
                no_drive,
                RuleSpec::new("older:1y", Action::Exclude),
            ],
            &plans(),
            "/home/u",
        )
        .unwrap()
    }

    fn spec(path: &str, expect: Expect) -> TestSpec {
        TestSpec {
            name: None,
            path: path.to_owned(),
            expect,
            to: None,
            kind: None,
            size: None,
            age: None,
            markers: Vec::new(),
            gitignored: false,
        }
    }

    fn run(spec: TestSpec) -> TestOutcome {
        RuleTest::new(spec, &plans(), "/home/u")
            .unwrap()
            .run(&engine(), &CTX)
    }

    #[test]
    fn passes_and_fails_on_the_verdict() {
        assert!(run(spec("~/Documents/a.txt", Expect::Include)).passed);
        assert!(run(spec("~/Music/a.mp3", Expect::Exclude)).passed);
        let failed = run(spec("~/Music/a.mp3", Expect::Include));
        assert!(!failed.passed);
        assert_eq!(
            failed.problems,
            ["expected it in, but it is not selected (no rule includes it)"]
        );
    }

    #[test]
    fn checks_the_exact_plans() {
        let mut iso = spec("~/Documents/x.iso", Expect::Include);
        iso.to = Some(vec![PlanId::new("b2").unwrap()]);
        assert!(run(iso.clone()).passed);
        iso.to = Some(plans());
        assert_eq!(
            run(iso).problems,
            ["expected plans [b2, drive], but it goes to [b2]"]
        );
    }

    #[test]
    fn describes_metadata() {
        let mut marked = spec("~/Documents/vm/", Expect::Exclude);
        marked.markers = vec![".nobackup".to_owned()];
        assert!(run(marked).passed);

        let mut old = spec("~/Documents/old.txt", Expect::Exclude);
        old.age = Some("2y".to_owned());
        let outcome = run(old);
        assert!(outcome.passed, "{:?}", outcome.problems);
    }

    #[test]
    fn rejects_bad_tests() {
        let mut bad = spec("Documents/a", Expect::Exclude);
        bad.to = Some(vec![PlanId::new("nowhere").unwrap()]);
        bad.size = Some("lots".to_owned());
        bad.markers = vec!["x".to_owned()];
        let problems = RuleTest::new(bad, &plans(), "/home/u").unwrap_err();
        assert_eq!(problems.len(), 5, "{problems:?}");
    }
}
