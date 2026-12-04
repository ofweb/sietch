//! A `[[rule]]` as written in config.

use std::fmt;

use serde::de::{self, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use sietch_types::{PlanId, Retention, RuleName};

use crate::matcher::MatcherSpec;

/// What a rule does to the paths it matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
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

/// Hook names, written as one string or a list.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct Hooks(pub Vec<String>);

impl fmt::Display for Hooks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.join(", "))
    }
}

impl<'de> Deserialize<'de> for Hooks {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct HooksVisitor;

        impl<'de> Visitor<'de> for HooksVisitor {
            type Value = Hooks;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a hook name or a list of hook names")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                Ok(Hooks(vec![value.to_owned()]))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut hooks = Vec::new();
                while let Some(hook) = seq.next_element()? {
                    hooks.push(hook);
                }
                Ok(Hooks(hooks))
            }
        }

        deserializer.deserialize_any(HooksVisitor)
    }
}

/// Attributes a rule sets on the paths it matches (`set = { ... }`). Each one
/// follows last-match-wins on its own.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attributes {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hooks: Option<Hooks>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention: Option<Retention>,
}

impl Attributes {
    pub const fn is_empty(&self) -> bool {
        self.hooks.is_none() && self.retention.is_none()
    }
}

/// One `[[rule]]` entry. Rules are evaluated in list order; the last match
/// wins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<RuleName>,
    #[serde(rename = "match")]
    pub matcher: MatcherSpec,
    /// A rule without an action only changes routing or attributes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Vec<PlanId>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub to_add: Vec<PlanId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub to_remove: Vec<PlanId>,
    #[serde(default, skip_serializing_if = "Attributes::is_empty")]
    pub set: Attributes,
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
            set: Attributes::default(),
            enabled: true,
        }
    }

    pub(crate) fn routes(&self) -> bool {
        self.to.is_some() || !self.to_add.is_empty() || !self.to_remove.is_empty()
    }
}
