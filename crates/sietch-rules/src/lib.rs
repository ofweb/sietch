//! Pure rule engine: matches file metadata and decides selection and routing.
//!
//! Full matcher parsing, evaluation, and subtree pruning are implemented in M1.

use serde::{Deserialize, Serialize};
use sietch_types::{ByteSize, PlanId, RuleName};
use thiserror::Error;

/// Errors produced while compiling rules.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RuleError {
    #[error("invalid matcher `{expression}`: {reason}")]
    InvalidMatcher { expression: String, reason: String },
}

/// Kind of filesystem entry inspected by the rule engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    File,
    Dir,
    Symlink,
}

/// Pure file metadata passed into the rule engine without touching the filesystem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileMeta {
    pub path: String,
    pub kind: FileKind,
    pub size: ByteSize,
}

/// Action a rule applies when it matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Include,
    Exclude,
}

/// Final inclusion verdict for a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Included,
    Excluded,
    NotSelected,
}

/// Result of evaluating the rule list for a single path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evaluation {
    pub verdict: Verdict,
    pub plans: Vec<PlanId>,
    pub decided_by: Option<RuleRef>,
}

/// Position (1-based) and optional name identifying a rule in the ordered list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleRef {
    pub position: usize,
    pub name: Option<RuleName>,
}

/// Placeholder rule engine populated in M1.
#[derive(Debug, Clone, Default)]
pub struct Engine;

impl Engine {
    /// Default-exclude evaluation when no rules are configured.
    pub fn evaluate(&self, _file: &FileMeta) -> Evaluation {
        Evaluation {
            verdict: Verdict::NotSelected,
            plans: Vec::new(),
            decided_by: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_engine_does_not_select_files() {
        let engine = Engine;
        let file = FileMeta {
            path: "/home/user/Documents/notes.txt".to_owned(),
            kind: FileKind::File,
            size: ByteSize::from_bytes(128),
        };
        let eval = engine.evaluate(&file);
        assert_eq!(eval.verdict, Verdict::NotSelected);
        assert!(eval.plans.is_empty());
        assert!(eval.decided_by.is_none());
    }
}
