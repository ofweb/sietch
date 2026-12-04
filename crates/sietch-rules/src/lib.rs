//! Pure rule engine: matches file metadata and decides selection and routing.
//!
//! Rules are evaluated in list order and the last match wins. A rule that
//! matches a folder covers everything inside it, so a later rule can still
//! re-include a path inside an excluded folder. Nothing here touches the
//! filesystem: the walk (in `sietch-walk`) gathers [`FileMeta`] and asks the
//! [`Engine`].

mod engine;
mod matcher;
mod meta;
mod preview;
mod rule;
mod testing;

pub use engine::{
    Coverage, Decided, Engine, Explanation, MAX_PLANS, Outcome, PlanMask, PlanRoute, Roots,
    RuleDiagnostic, RuleIdx, RuleMatch, RuleRef, Verdict,
};
pub use matcher::{MAX_MARKERS, Matcher, MatcherError, MatcherSpec};
pub use meta::{
    EvalContext, FileKind, FileMeta, MarkerSet, ancestry, expand_home, file_name, is_within,
    normalize, tilde,
};
pub use preview::{
    NodeView, PlanTotals, Preview, PreviewBuilder, PreviewNode, PreviewView, State, Totals,
};
pub use rule::{Action, Attributes, Hooks, RuleSpec};
pub use testing::{Expect, RuleTest, TestOutcome, TestSpec};
