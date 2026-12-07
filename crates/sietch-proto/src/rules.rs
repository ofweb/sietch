//! The Rules page's shapes: config files as staged in the browser, what the
//! browser's own copy of the rule engine (`sietch-wasm`) says about them,
//! and the daemon's preview, explanation and config history.

use serde::{Deserialize, Serialize};
use sietch_rules::{Explanation, RuleSpec};
use sietch_types::{PlanId, UnixTime};

/// One config file's text: as it is, or as an edit would leave it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ConfigText {
    /// Relative to the config folder: `sietch.toml`, `conf.d/work.toml`.
    pub path: String,
    pub text: String,
}

/// Where something is written: a config file and a 1-based line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct WrittenAt {
    pub file: String,
    pub line: usize,
}

/// One problem with config text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Problem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<WrittenAt>,
    pub message: String,
}

/// One rule, in evaluation order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RuleRow {
    /// 1-based, across every file; later rules win.
    pub position: usize,
    pub at: WrittenAt,
    /// Its index among its file's `[[rule]]` entries, which edits name.
    pub index: usize,
    pub spec: RuleSpec,
}

/// One `[[test]]` and how it went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct TestRow {
    /// `test #2 `name``.
    pub label: String,
    pub at: WrittenAt,
    pub path: String,
    pub passed: bool,
    /// What didn't match, for a failed test.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
}

/// Config text as the rule engine sees it: its rules, plans and tests, or
/// why it doesn't load.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Checked {
    /// Empty when the config doesn't load.
    pub rules: Vec<RuleRow>,
    pub plans: Vec<PlanId>,
    pub tests: Vec<TestRow>,
    /// Why the config doesn't load; empty when it does.
    pub problems: Vec<Problem>,
}

/// An edit to one config file's rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "edit", rename_all = "snake_case")]
pub enum RuleEdit {
    /// Moves the rule at `from` to index `to` among the file's rules.
    Move {
        from: usize,
        to: usize,
    },
    Enable {
        index: usize,
        enabled: bool,
    },
    /// Puts `rule` in place of the rule at `index`, keeping its comments.
    Replace {
        index: usize,
        rule: RuleSpec,
    },
    /// Adds `rule` at `index`; the file's rule count adds it last.
    Insert {
        index: usize,
        rule: RuleSpec,
    },
    Remove {
        index: usize,
    },
}

/// What the browser asks its rule engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "call", rename_all = "snake_case")]
pub enum EngineCall {
    /// Loads `files`, with `~` meaning `home`, and runs their tests.
    Check {
        files: Vec<ConfigText>,
        home: String,
    },
    /// Edits one file's text.
    Edit { text: String, edit: RuleEdit },
    /// Problems with one rule on its own, for the editor: its matcher, and
    /// plans that aren't among `plans`.
    Validate {
        rule: RuleSpec,
        plans: Vec<PlanId>,
        home: String,
    },
}

/// What the browser's rule engine answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "answer", rename_all = "snake_case")]
pub enum EngineAnswer {
    Checked(Checked),
    Edited {
        text: String,
    },
    Validated {
        problems: Vec<String>,
    },
    /// The call couldn't be made: the edit doesn't apply, or the call
    /// isn't one this engine knows.
    Failed {
        message: String,
    },
}

/// Every rule that matched a path on this computer, and what won.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ExplainView {
    #[serde(flatten)]
    pub explanation: Explanation,
    /// Whether the path is there; one that isn't is explained as a file.
    pub exists: bool,
}

/// One change to this device's config, made through sietch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ConfigChange {
    /// Counts up; `sietch config revert <id>` goes back to before it.
    pub id: u64,
    pub at: UnixTime,
    pub summary: String,
    /// The files it changed.
    pub files: Vec<String>,
}
