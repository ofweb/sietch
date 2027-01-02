//! A `[[rule]]` as written in config.

use std::fmt;

use serde::{Deserialize, Serialize};
use sietch_types::{PlanId, RuleName};

use crate::matcher::MatcherSpec;

/// What a rule does to the paths it matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum Action {
    Include,
    Exclude,
}

impl Action {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Include => "include",
            Self::Exclude => "exclude",
        }
    }
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One `[[rule]]` entry. Rules are evaluated in list order; the last match
/// wins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RuleSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<RuleName>,
    #[serde(rename = "match")]
    pub matcher: MatcherSpec,
    /// A rule without an action only changes routing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Vec<PlanId>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub to_add: Vec<PlanId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub to_remove: Vec<PlanId>,
    /// Apply this routing edit only to paths currently routed to this plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub if_routed_to: Option<PlanId>,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
}

const fn enabled_by_default() -> bool {
    true
}

impl RuleSpec {
    /// A rule with just a matcher and an action, for tests and builders.
    pub fn new(matcher: impl Into<String>, action: Action) -> Self {
        Self {
            name: None,
            matcher: MatcherSpec::Expr(matcher.into()),
            action: Some(action),
            to: None,
            to_add: Vec::new(),
            to_remove: Vec::new(),
            if_routed_to: None,
            enabled: true,
        }
    }

    pub(crate) fn routes(&self) -> bool {
        self.to.is_some() || !self.to_add.is_empty() || !self.to_remove.is_empty()
    }
}
