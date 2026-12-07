//! The preview tree: outcomes summed up folder by folder, with folders whose
//! whole contents were decided the same way collapsed into one node.
//!
//! The walk builds it bottom-up, so a collapsed folder's contents are dropped
//! as soon as the folder is done and memory stays small even for a home
//! folder.

use serde::{Deserialize, Serialize};
use sietch_types::{ByteSize, PlanId};

use crate::engine::{Engine, Outcome, PlanMask, RuleRef, Verdict};
use crate::meta::FileKind;

/// Files and bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Totals {
    pub files: u64,
    pub bytes: ByteSize,
}

impl Totals {
    fn add(&mut self, other: Self) {
        self.files += other.files;
        self.bytes = ByteSize::from_bytes(self.bytes.as_bytes() + other.bytes.as_bytes());
    }

    const fn one(size: ByteSize) -> Self {
        Self {
            files: 1,
            bytes: size,
        }
    }
}

/// What a node shows: in, out, partly in, or not selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum State {
    In,
    Out,
    Partly,
    NotSelected,
}

impl State {
    pub const fn label(self) -> &'static str {
        match self {
            Self::In => "in",
            Self::Out => "out",
            Self::Partly => "partly",
            Self::NotSelected => "not selected",
        }
    }
}

/// Whether everything in a subtree was decided the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Uniformity {
    Empty,
    Same(Outcome),
    Mixed,
}

impl Uniformity {
    fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::Empty, x) | (x, Self::Empty) => x,
            (Self::Same(a), Self::Same(b)) if a == b => Self::Same(a),
            _ => Self::Mixed,
        }
    }
}

/// One node of the preview tree.
#[derive(Debug, Clone)]
pub struct PreviewNode {
    pub name: String,
    pub kind: FileKind,
    /// The node's own outcome. For a folder, what it decides for itself;
    /// its contents may differ (see [`PreviewNode::uniform`]).
    pub outcome: Outcome,
    uniformity: Uniformity,
    has_in: bool,
    has_out: bool,
    /// Files (and symlinks) that are in.
    pub included: Totals,
    /// Files seen that are out or not selected. Folders that weren't looked
    /// into aren't counted.
    pub left_out: Totals,
    /// Included files per plan, indexed like [`Engine::plans`].
    pub per_plan: Vec<Totals>,
    /// A folder that wasn't looked into: nothing inside could be in.
    pub not_walked: bool,
    /// Why the walk couldn't read this path, if it couldn't.
    pub error: Option<String>,
    /// Folders that couldn't be read, in this subtree.
    pub errors: u64,
    /// Empty for files and for collapsed folders.
    pub children: Vec<PreviewNode>,
}

impl PreviewNode {
    /// The outcome every path in this subtree shares, if they all share one.
    pub const fn uniform(&self) -> Option<Outcome> {
        match self.uniformity {
            Uniformity::Same(outcome) => Some(outcome),
            Uniformity::Empty => Some(self.outcome),
            Uniformity::Mixed => None,
        }
    }

    pub const fn state(&self) -> State {
        match (self.has_in, self.has_out) {
            (true, true) => State::Partly,
            (true, false) => State::In,
            (false, _) => match self.uniform() {
                Some(Outcome {
                    verdict: Verdict::NotSelected,
                    ..
                }) => State::NotSelected,
                _ => State::Out,
            },
        }
    }

    /// Whether the folder's contents were folded into this node.
    pub fn collapsed(&self) -> bool {
        self.kind == FileKind::Dir
            && !self.not_walked
            && self.error.is_none()
            && matches!(self.uniformity, Uniformity::Same(_))
    }
}

/// Builds preview nodes for one engine, optionally for one plan.
#[derive(Debug, Clone, Copy)]
pub struct PreviewBuilder<'e> {
    engine: &'e Engine,
    plan: Option<usize>,
}

impl<'e> PreviewBuilder<'e> {
    /// `plan` narrows the preview to what goes to that plan (an index into
    /// [`Engine::plans`]): anything included for other plans only shows as
    /// not selected.
    pub const fn new(engine: &'e Engine, plan: Option<usize>) -> Self {
        Self { engine, plan }
    }

    pub const fn engine(&self) -> &'e Engine {
        self.engine
    }

    fn view(&self, outcome: Outcome) -> Outcome {
        match self.plan {
            None => outcome,
            Some(plan) if outcome.goes_to(plan) => Outcome {
                plans: PlanMask::single(plan),
                ..outcome
            },
            Some(_) if outcome.verdict == Verdict::Included => Outcome::NOT_SELECTED,
            Some(_) => outcome,
        }
    }

    fn blank(&self, name: String, kind: FileKind, outcome: Outcome) -> PreviewNode {
        PreviewNode {
            name,
            kind,
            outcome,
            uniformity: Uniformity::Empty,
            has_in: false,
            has_out: false,
            included: Totals::default(),
            left_out: Totals::default(),
            per_plan: vec![Totals::default(); self.engine.plans().len()],
            not_walked: false,
            error: None,
            errors: 0,
            children: Vec::new(),
        }
    }

    /// A file or symlink.
    pub fn file(
        &self,
        name: String,
        kind: FileKind,
        size: ByteSize,
        outcome: Outcome,
    ) -> PreviewNode {
        let outcome = self.view(outcome);
        let mut node = self.blank(name, kind, outcome);
        node.uniformity = Uniformity::Same(outcome);
        if outcome.verdict == Verdict::Included {
            node.has_in = true;
            node.included = Totals::one(size);
            for plan in outcome.plans.indices() {
                node.per_plan[plan] = Totals::one(size);
            }
        } else {
            node.has_out = true;
            node.left_out = Totals::one(size);
        }
        node
    }

    /// A folder the walk didn't look into.
    pub fn not_walked(&self, name: String, outcome: Outcome) -> PreviewNode {
        let outcome = self.view(outcome);
        let mut node = self.blank(name, FileKind::Dir, outcome);
        node.uniformity = Uniformity::Same(outcome);
        node.not_walked = true;
        node.has_out = true;
        node
    }

    /// A path the walk couldn't read.
    pub fn unreadable(
        &self,
        name: String,
        kind: FileKind,
        outcome: Outcome,
        error: String,
    ) -> PreviewNode {
        let mut node = self.blank(name, kind, self.view(outcome));
        node.uniformity = Uniformity::Mixed;
        node.error = Some(error);
        node.errors = 1;
        node
    }

    /// A folder, from its own outcome and its children. Collapses the folder
    /// when everything inside was decided the same way.
    pub fn dir(
        &self,
        name: String,
        outcome: Outcome,
        mut children: Vec<PreviewNode>,
    ) -> PreviewNode {
        let outcome = self.view(outcome);
        let mut node = self.blank(name, FileKind::Dir, outcome);
        for child in &children {
            node.uniformity = node.uniformity.merge(child.uniformity);
            node.has_in |= child.has_in;
            node.has_out |= child.has_out;
            node.included.add(child.included);
            node.left_out.add(child.left_out);
            for (sum, part) in node.per_plan.iter_mut().zip(&child.per_plan) {
                sum.add(*part);
            }
            node.errors += child.errors;
        }
        if node.uniformity == Uniformity::Mixed {
            children.sort_by(|a, b| a.name.cmp(&b.name));
            node.children = children;
        }
        node
    }

    /// A preview of `roots` (absolute paths and their nodes).
    pub fn finish(&self, roots: Vec<(String, PreviewNode)>) -> Preview {
        let mut included = Totals::default();
        let mut left_out = Totals::default();
        let mut per_plan = vec![Totals::default(); self.engine.plans().len()];
        let mut errors = 0;
        for (_, node) in &roots {
            included.add(node.included);
            left_out.add(node.left_out);
            for (sum, part) in per_plan.iter_mut().zip(&node.per_plan) {
                sum.add(*part);
            }
            errors += node.errors;
        }
        let plans = self
            .engine
            .plans()
            .iter()
            .zip(per_plan)
            .enumerate()
            .filter(|(idx, _)| self.plan.is_none_or(|p| p == *idx))
            .map(|(_, (plan, totals))| PlanTotals {
                plan: plan.clone(),
                totals,
            })
            .collect();
        Preview {
            roots,
            included,
            left_out,
            plans,
            errors,
        }
    }
}

/// Totals for one plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PlanTotals {
    pub plan: PlanId,
    #[serde(flatten)]
    pub totals: Totals,
}

/// The rules applied to some folders.
#[derive(Debug, Clone)]
pub struct Preview {
    pub roots: Vec<(String, PreviewNode)>,
    pub included: Totals,
    pub left_out: Totals,
    pub plans: Vec<PlanTotals>,
    pub errors: u64,
}

/// A node as JSON: rules and plans by name, children only when not collapsed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct NodeView {
    pub name: String,
    pub path: String,
    pub kind: FileKind,
    pub state: State,
    /// The rule that decided everything here, when one rule did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<RuleRef>,
    /// The plans everything here goes to, when that is the same throughout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plans: Option<Vec<PlanId>>,
    pub included: Totals,
    pub left_out: Totals,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_walked: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub collapsed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<NodeView>,
}

/// The whole preview as JSON.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PreviewView {
    pub roots: Vec<NodeView>,
    pub included: Totals,
    pub left_out: Totals,
    pub plans: Vec<PlanTotals>,
    pub errors: u64,
}

impl Preview {
    pub fn view(&self, engine: &Engine) -> PreviewView {
        PreviewView {
            roots: self
                .roots
                .iter()
                .map(|(path, node)| node_view(engine, node, path.clone()))
                .collect(),
            included: self.included,
            left_out: self.left_out,
            plans: self.plans.clone(),
            errors: self.errors,
        }
    }
}

fn node_view(engine: &Engine, node: &PreviewNode, path: String) -> NodeView {
    let uniform = node.uniform();
    let children = node
        .children
        .iter()
        .map(|child| {
            let child_path = if path.ends_with('/') {
                format!("{path}{}", child.name)
            } else {
                format!("{path}/{}", child.name)
            };
            node_view(engine, child, child_path)
        })
        .collect();
    NodeView {
        name: node.name.clone(),
        kind: node.kind,
        state: node.state(),
        rule: uniform
            .and_then(|o| o.decided_by)
            .map(|idx| engine.rule_ref(idx)),
        plans: uniform
            .filter(|o| o.verdict == Verdict::Included)
            .map(|o| engine.plan_ids(o.plans)),
        included: node.included,
        left_out: node.left_out,
        not_walked: node.not_walked,
        collapsed: node.collapsed(),
        error: node.error.clone(),
        children,
        path,
    }
}

#[cfg(test)]
mod tests {
    use sietch_types::PlanId;

    use super::*;
    use crate::engine::RuleIdx;
    use crate::rule::{Action, RuleSpec};

    fn engine() -> Engine {
        let mut docs = RuleSpec::new("glob:/d/**", Action::Include);
        docs.to = Some(vec![PlanId::new("a").unwrap(), PlanId::new("b").unwrap()]);
        Engine::new(
            vec![docs, RuleSpec::new("name:t", Action::Exclude)],
            &[PlanId::new("a").unwrap(), PlanId::new("b").unwrap()],
            "/h",
        )
        .unwrap()
    }

    fn included(_engine: &Engine) -> Outcome {
        Outcome {
            verdict: Verdict::Included,
            decided_by: Some(RuleIdx::new(0)),
            plans: PlanMask::single(0).union(PlanMask::single(1)),
        }
    }

    fn excluded() -> Outcome {
        Outcome {
            verdict: Verdict::Excluded,
            decided_by: Some(RuleIdx::new(1)),
            plans: PlanMask::EMPTY,
        }
    }

    #[test]
    fn uniform_folders_collapse() {
        let e = engine();
        let b = PreviewBuilder::new(&e, None);
        let inc = included(&e);
        let files = vec![
            b.file("x".into(), FileKind::File, ByteSize::from_bytes(10), inc),
            b.file("y".into(), FileKind::File, ByteSize::from_bytes(5), inc),
        ];
        let dir = b.dir("sub".into(), Outcome::NOT_SELECTED, files);
        assert!(dir.collapsed());
        assert_eq!(dir.state(), State::In);
        assert_eq!(dir.uniform(), Some(inc));
        assert_eq!(dir.included.files, 2);
        assert_eq!(dir.per_plan[1].bytes, ByteSize::from_bytes(15));
    }

    #[test]
    fn mixed_folders_keep_their_children_sorted() {
        let e = engine();
        let b = PreviewBuilder::new(&e, None);
        let children = vec![
            b.not_walked("t".into(), excluded()),
            b.file(
                "a".into(),
                FileKind::File,
                ByteSize::from_bytes(1),
                included(&e),
            ),
        ];
        let dir = b.dir("d".into(), Outcome::NOT_SELECTED, children);
        assert!(!dir.collapsed());
        assert_eq!(dir.state(), State::Partly);
        let names: Vec<_> = dir.children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["a", "t"]);

        let view = b.finish(vec![("/d".into(), dir)]).view(&e);
        assert_eq!(view.roots[0].children[1].path, "/d/t");
        assert!(view.roots[0].children[1].not_walked);
        assert_eq!(view.roots[0].children[1].rule.as_ref().unwrap().position, 2);
        assert_eq!(view.plans.len(), 2);
    }

    #[test]
    fn plan_view_hides_other_plans() {
        let e = engine();
        let only_a = Outcome {
            plans: PlanMask::single(0),
            ..included(&e)
        };
        let b = PreviewBuilder::new(&e, Some(1));
        let node = b.file("x".into(), FileKind::File, ByteSize::from_bytes(3), only_a);
        assert_eq!(node.state(), State::NotSelected);
        let both = b.file(
            "y".into(),
            FileKind::File,
            ByteSize::from_bytes(3),
            included(&e),
        );
        assert_eq!(both.state(), State::In);
        let preview = b.finish(vec![("/x".into(), node), ("/y".into(), both)]);
        assert_eq!(preview.plans.len(), 1);
        assert_eq!(preview.plans[0].plan.as_str(), "b");
        assert_eq!(preview.plans[0].totals.files, 1);
    }

    #[test]
    fn empty_folders_show_their_own_outcome() {
        let e = engine();
        let b = PreviewBuilder::new(&e, None);
        let dir = b.dir("empty".into(), excluded(), Vec::new());
        assert!(!dir.collapsed());
        assert_eq!(dir.state(), State::Out);
    }
}
