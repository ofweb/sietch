//! Evaluation: which rules cover a path, the verdict, the plans and the
//! attributes, and whether a folder needs to be walked.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use sietch_types::{PlanId, Retention, RuleName};

use crate::matcher::{CompileCtx, Matcher};
use crate::meta::{EvalContext, FileKind, FileMeta, is_within};
use crate::rule::{Action, Hooks, RuleSpec};

/// At most this many plans, so a path's plans fit a [`PlanMask`].
pub const MAX_PLANS: usize = 64;

/// Final verdict for a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// The last matching rule with an action includes it.
    Included,
    /// The last matching rule with an action excludes it.
    Excluded,
    /// No rule with an action matches it (default exclude).
    NotSelected,
}

impl Verdict {
    /// The word the UI and CLI use.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Included => "in",
            Self::Excluded => "out",
            Self::NotSelected => "not selected",
        }
    }
}

/// Position of a rule in the list, starting at 0. Shown to people as
/// [`RuleRef::position`], which starts at 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RuleIdx(u32);

impl RuleIdx {
    #[cfg(test)]
    pub(crate) const fn new(idx: u32) -> Self {
        Self(idx)
    }

    pub const fn get(self) -> usize {
        self.0 as usize
    }
}

/// How people refer to a rule: its 1-based position and its name.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RuleRef {
    pub position: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<RuleName>,
}

impl std::fmt::Display for RuleRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{}", self.position)?;
        if let Some(name) = &self.name {
            write!(f, " {name}")?;
        }
        Ok(())
    }
}

/// A set of plans, as a bit per entry of [`Engine::plans`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct PlanMask(u64);

impl PlanMask {
    pub const EMPTY: Self = Self(0);

    pub const fn single(index: usize) -> Self {
        Self(1 << index)
    }

    pub const fn contains(self, index: usize) -> bool {
        self.0 & (1 << index) != 0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    pub fn indices(self) -> impl Iterator<Item = usize> {
        (0..MAX_PLANS).filter(move |&idx| self.contains(idx))
    }
}

/// The rules that cover a folder: those matching it or one of its ancestors.
/// A rule that matches a folder covers everything inside it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Coverage(Vec<u64>);

impl Coverage {
    pub fn contains(&self, idx: usize) -> bool {
        self.0
            .get(idx / 64)
            .is_some_and(|word| word & (1 << (idx % 64)) != 0)
    }

    fn insert(&mut self, idx: usize) {
        let word = idx / 64;
        if self.0.len() <= word {
            self.0.resize(word + 1, 0);
        }
        self.0[word] |= 1 << (idx % 64);
    }
}

/// Verdict, deciding rule and plans for one path: what the walk keeps per
/// path. [`Engine::explain`] gives the full story.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Outcome {
    pub verdict: Verdict,
    pub decided_by: Option<RuleIdx>,
    /// Empty unless included.
    pub plans: PlanMask,
}

impl Outcome {
    pub const NOT_SELECTED: Self = Self {
        verdict: Verdict::NotSelected,
        decided_by: None,
        plans: PlanMask::EMPTY,
    };

    /// Whether the path goes to the plan at `plan`.
    pub const fn goes_to(&self, plan: usize) -> bool {
        matches!(self.verdict, Verdict::Included) && self.plans.contains(plan)
    }
}

/// A problem with one rule, found while compiling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleDiagnostic {
    /// Index into the rule list, starting at 0.
    pub rule: usize,
    pub message: String,
}

#[derive(Debug, Clone)]
struct CompiledRule {
    spec: RuleSpec,
    matcher: Matcher,
    to: Option<PlanMask>,
    to_add: PlanMask,
    to_remove: PlanMask,
}

/// Folders to start a walk from, from the include rules.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Roots {
    /// Absolute folders (or files), none inside another.
    pub paths: Vec<String>,
    /// Include rules that can match anywhere, so they only apply inside the
    /// folders of other rules (or a path given to preview).
    pub unscoped: Vec<RuleRef>,
}

/// A rule list compiled for evaluation.
#[derive(Debug, Clone)]
pub struct Engine {
    rules: Vec<CompiledRule>,
    plans: Vec<PlanId>,
    markers: Vec<String>,
    uses_gitignore: bool,
    home: String,
    /// Enabled include rules, for deciding whether a folder needs walking.
    includes: Vec<usize>,
}

impl Engine {
    /// Compiles `rules` against the known `plans`. `home` replaces `~`.
    /// Returns every problem found, not just the first.
    pub fn new(
        rules: Vec<RuleSpec>,
        plans: &[PlanId],
        home: &str,
    ) -> Result<Self, Vec<RuleDiagnostic>> {
        let mut diagnostics = Vec::new();
        if plans.len() > MAX_PLANS {
            diagnostics.push(RuleDiagnostic {
                rule: 0,
                message: format!("at most {MAX_PLANS} plans are supported"),
            });
            return Err(diagnostics);
        }
        let mut ctx = CompileCtx {
            home: home.trim_end_matches('/').to_owned(),
            ..CompileCtx::default()
        };
        let mut names = BTreeSet::new();
        let mut compiled = Vec::with_capacity(rules.len());

        for (idx, spec) in rules.into_iter().enumerate() {
            let mut fail = |message: String| {
                diagnostics.push(RuleDiagnostic { rule: idx, message });
            };
            if let Some(name) = &spec.name
                && !names.insert(name.clone())
            {
                fail(format!("another rule is already named `{name}`"));
            }
            if spec.action == Some(Action::Exclude) && spec.routes() {
                fail("an exclude rule can't route to plans (`to`, `to_add`, `to_remove`)".into());
            }
            if spec.action == Some(Action::Exclude) && !spec.set.is_empty() {
                fail("an exclude rule can't set attributes".into());
            }
            if spec.action.is_none() && !spec.routes() && spec.set.is_empty() {
                fail("the rule does nothing: give it an `action`, plans or attributes".into());
            }

            let mut mask = |list: &[PlanId]| {
                let mut mask = PlanMask::EMPTY;
                for plan in list {
                    match plans.iter().position(|p| p == plan) {
                        Some(i) => mask = mask.union(PlanMask::single(i)),
                        None => diagnostics.push(RuleDiagnostic {
                            rule: idx,
                            message: format!("unknown plan `{plan}`"),
                        }),
                    }
                }
                mask
            };
            let to = spec.to.as_deref().map(&mut mask);
            let to_add = mask(&spec.to_add);
            let to_remove = mask(&spec.to_remove);

            match Matcher::compile(&spec.matcher, &mut ctx) {
                Ok(matcher) => compiled.push(CompiledRule {
                    spec,
                    matcher,
                    to,
                    to_add,
                    to_remove,
                }),
                Err(err) => diagnostics.push(RuleDiagnostic {
                    rule: idx,
                    message: err.to_string(),
                }),
            }
        }

        if !diagnostics.is_empty() {
            return Err(diagnostics);
        }
        let includes = compiled
            .iter()
            .enumerate()
            .filter(|(_, r)| r.spec.enabled && r.spec.action == Some(Action::Include))
            .map(|(idx, _)| idx)
            .collect();
        Ok(Self {
            rules: compiled,
            plans: plans.to_vec(),
            markers: ctx.markers,
            uses_gitignore: ctx.uses_gitignore,
            home: ctx.home,
            includes,
        })
    }

    pub fn rules(&self) -> impl ExactSizeIterator<Item = &RuleSpec> {
        self.rules.iter().map(|r| &r.spec)
    }

    pub fn plans(&self) -> &[PlanId] {
        &self.plans
    }

    pub fn plan_index(&self, plan: &PlanId) -> Option<usize> {
        self.plans.iter().position(|p| p == plan)
    }

    pub fn plan_ids(&self, mask: PlanMask) -> Vec<PlanId> {
        mask.indices().map(|i| self.plans[i].clone()).collect()
    }

    /// Marker file names the walk must look for in each folder.
    pub fn markers(&self) -> &[String] {
        &self.markers
    }

    /// Whether the walk must work out which paths `.gitignore` files ignore.
    pub const fn uses_gitignore(&self) -> bool {
        self.uses_gitignore
    }

    pub fn home(&self) -> &str {
        &self.home
    }

    pub fn rule_ref(&self, idx: RuleIdx) -> RuleRef {
        RuleRef {
            position: idx.get() + 1,
            name: self.rules[idx.get()].spec.name.clone(),
        }
    }

    fn covered(
        &self,
        idx: usize,
        parent: &Coverage,
        meta: &FileMeta<'_>,
        ctx: &EvalContext,
    ) -> bool {
        let rule = &self.rules[idx];
        rule.spec.enabled && (parent.contains(idx) || rule.matcher.matches(meta, ctx))
    }

    /// The rules covering `meta`: those covering its parent folder plus those
    /// matching it.
    pub fn cover(&self, parent: &Coverage, meta: &FileMeta<'_>, ctx: &EvalContext) -> Coverage {
        let mut cov = parent.clone();
        for (idx, rule) in self.rules.iter().enumerate() {
            if rule.spec.enabled && !parent.contains(idx) && rule.matcher.matches(meta, ctx) {
                cov.insert(idx);
            }
        }
        cov
    }

    /// The outcome for a path covered by `cov`.
    pub fn outcome_of(&self, cov: &Coverage) -> Outcome {
        self.fold(|idx| cov.contains(idx))
    }

    /// The outcome for `meta` inside a folder covered by `parent`, without
    /// building its coverage (for files, which have nothing inside).
    pub fn outcome(&self, parent: &Coverage, meta: &FileMeta<'_>, ctx: &EvalContext) -> Outcome {
        self.fold(|idx| self.covered(idx, parent, meta, ctx))
    }

    fn fold(&self, mut covered: impl FnMut(usize) -> bool) -> Outcome {
        let mut out = Outcome::NOT_SELECTED;
        for (idx, rule) in self.rules.iter().enumerate() {
            if !covered(idx) {
                continue;
            }
            if let Some(action) = rule.spec.action {
                out.verdict = match action {
                    Action::Include => Verdict::Included,
                    Action::Exclude => Verdict::Excluded,
                };
                out.decided_by = Some(RuleIdx(idx as u32));
            }
            if let Some(to) = rule.to {
                out.plans = to;
            }
            out.plans = out.plans.union(rule.to_add).without(rule.to_remove);
        }
        if out.verdict != Verdict::Included {
            out.plans = PlanMask::EMPTY;
        }
        out
    }

    /// Whether the walk has to look inside folder `dir`, given its outcome.
    /// An included folder is always walked. Otherwise only if a later include
    /// rule could match something inside it.
    pub fn should_descend(&self, dir: &str, outcome: &Outcome) -> bool {
        if outcome.verdict == Verdict::Included {
            return true;
        }
        let after = outcome.decided_by.map_or(0, |idx| idx.get() + 1);
        self.includes
            .iter()
            .filter(|&&idx| idx >= after)
            .any(|&idx| self.rules[idx].matcher.could_match_below(dir))
    }

    /// Where to start walking from, from the include rules' globs.
    pub fn roots(&self) -> Roots {
        let mut paths = Vec::new();
        let mut unscoped = Vec::new();
        for &idx in &self.includes {
            match self.rules[idx].matcher.scope() {
                Some(scope) => paths.extend(scope),
                None => unscoped.push(self.rule_ref(RuleIdx(idx as u32))),
            }
        }
        paths.sort();
        paths.dedup();
        let mut outer: Vec<String> = Vec::new();
        for path in paths {
            if !outer.iter().any(|o| is_within(&path, o)) {
                outer.push(path);
            }
        }
        Roots {
            paths: outer,
            unscoped,
        }
    }

    fn decided<T>(&self, value: Option<(T, RuleIdx)>) -> Option<Decided<T>> {
        value.map(|(value, by)| Decided {
            value,
            by: self.rule_ref(by),
        })
    }

    /// The full story for the last path of `chain`. `chain` holds the path's
    /// ancestors, root first, then the path itself.
    pub fn explain(&self, chain: &[FileMeta<'_>], ctx: &EvalContext) -> Explanation {
        let Some(target) = chain.last() else {
            return Explanation::default();
        };
        let mut matches = Vec::new();
        let mut covered = Vec::with_capacity(self.rules.len());
        for (idx, rule) in self.rules.iter().enumerate() {
            // Report a match on the path itself over one through a folder.
            let hit = rule
                .spec
                .enabled
                .then(|| {
                    Some(target)
                        .filter(|meta| rule.matcher.matches(meta, ctx))
                        .or_else(|| chain.iter().find(|meta| rule.matcher.matches(meta, ctx)))
                })
                .flatten();
            covered.push(hit.is_some());
            if let Some(meta) = hit {
                matches.push(RuleMatch {
                    rule: self.rule_ref(RuleIdx(idx as u32)),
                    action: rule.spec.action,
                    via: (meta.path != target.path).then(|| meta.path.to_owned()),
                });
            }
        }

        let outcome = self.fold(|idx| covered[idx]);
        let mut plans: Vec<(usize, RuleIdx)> = Vec::new();
        let mut hooks = None;
        let mut retention = None;
        for (idx, rule) in self.rules.iter().enumerate().filter(|(i, _)| covered[*i]) {
            let by = RuleIdx(idx as u32);
            if let Some(to) = rule.to {
                plans = to.indices().map(|p| (p, by)).collect();
            }
            for p in rule.to_add.indices() {
                plans.retain(|(q, _)| *q != p);
                plans.push((p, by));
            }
            plans.retain(|(p, _)| !rule.to_remove.contains(*p));
            if let Some(value) = &rule.spec.set.hooks {
                hooks = Some((value.clone(), by));
            }
            if let Some(value) = rule.spec.set.retention {
                retention = Some((value, by));
            }
        }

        let included = outcome.verdict == Verdict::Included;
        plans.sort_by_key(|(p, _)| *p);
        Explanation {
            path: target.path.to_owned(),
            kind: Some(target.kind),
            matches,
            verdict: outcome.verdict,
            decided_by: outcome.decided_by.map(|idx| self.rule_ref(idx)),
            plans: if included {
                plans
                    .into_iter()
                    .map(|(p, by)| PlanRoute {
                        plan: self.plans[p].clone(),
                        by: self.rule_ref(by),
                    })
                    .collect()
            } else {
                Vec::new()
            },
            hooks: self.decided(hooks.filter(|_| included)),
            retention: self.decided(retention.filter(|_| included)),
        }
    }
}

/// One rule that matched, in [`Explanation::matches`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleMatch {
    pub rule: RuleRef,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
    /// The folder the rule matched, when it matched an ancestor rather than
    /// the path itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
}

/// A plan a path goes to, and the rule that put it there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlanRoute {
    pub plan: PlanId,
    pub by: RuleRef,
}

/// An attribute value and the rule that set it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Decided<T> {
    pub value: T,
    pub by: RuleRef,
}

/// Every rule that matched a path, in order, and what they decided.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Explanation {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<FileKind>,
    pub matches: Vec<RuleMatch>,
    pub verdict: Verdict,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<RuleRef>,
    pub plans: Vec<PlanRoute>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hooks: Option<Decided<Hooks>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retention: Option<Decided<Retention>>,
}

impl Default for Explanation {
    fn default() -> Self {
        Self {
            path: String::new(),
            kind: None,
            matches: Vec::new(),
            verdict: Verdict::NotSelected,
            decided_by: None,
            plans: Vec::new(),
            hooks: None,
            retention: None,
        }
    }
}
