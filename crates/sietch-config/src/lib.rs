//! Pure configuration schema, parsing, and validation.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sietch_types::{DestinationId, PlanId, RepoUrl, RuleName, SecretRef};
use thiserror::Error;

/// Errors returned while parsing or validating sietch configuration.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to parse configuration TOML: {0}")]
    Parse(#[from] toml::de::Error),

    #[error("plan `{plan}` references unknown destination `{destination}`")]
    UnknownDestination {
        plan: PlanId,
        destination: DestinationId,
    },

    #[error("rule `{rule}` references unknown plan `{plan}`")]
    UnknownPlan { rule: String, plan: PlanId },

    #[error("duplicate rule name `{0}`")]
    DuplicateRuleName(RuleName),
}

/// Top-level sietch configuration loaded from `sietch.toml` and `conf.d/*.toml`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub destination: BTreeMap<DestinationId, DestinationConfig>,
    #[serde(default)]
    pub plan: BTreeMap<PlanId, PlanConfig>,
    #[serde(default)]
    pub rule: Vec<RuleConfig>,
}

/// Storage destination configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DestinationConfig {
    pub repo: RepoUrl,
    pub password: SecretRef,
}

/// Priority class for jobs queued by a plan or item.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobPriority {
    Urgent,
    #[default]
    Normal,
    Background,
}

/// Recurring backup plan configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanConfig {
    pub destination: DestinationId,
    pub schedule: String,
    #[serde(default)]
    pub priority: JobPriority,
}

/// Action taken when a rule matches a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleAction {
    Include,
    Exclude,
}

/// Single `[[rule]]` entry in evaluation order (last matching rule wins).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleConfig {
    #[serde(default)]
    pub name: Option<RuleName>,
    #[serde(rename = "match")]
    pub matcher: toml::Value,
    pub action: RuleAction,
    #[serde(default)]
    pub to: Vec<PlanId>,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

const fn default_enabled() -> bool {
    true
}

impl Config {
    /// Parse a TOML document and validate cross-references.
    pub fn from_toml(input: &str) -> Result<Self, ConfigError> {
        let config: Self = toml::from_str(input)?;
        config.validate()?;
        Ok(config)
    }

    /// Validate cross-references across destinations, plans, and rules.
    pub fn validate(&self) -> Result<(), ConfigError> {
        for (plan_id, plan) in &self.plan {
            if !self.destination.contains_key(&plan.destination) {
                return Err(ConfigError::UnknownDestination {
                    plan: plan_id.clone(),
                    destination: plan.destination.clone(),
                });
            }
        }

        let mut seen_names = BTreeSet::new();
        for (idx, rule) in self.rule.iter().enumerate() {
            if let Some(name) = &rule.name
                && !seen_names.insert(name.clone())
            {
                return Err(ConfigError::DuplicateRuleName(name.clone()));
            }
            for plan in &rule.to {
                if !self.plan.contains_key(plan) {
                    let label = rule
                        .name
                        .as_ref()
                        .map_or_else(|| format!("#{}", idx + 1), ToString::to_string);
                    return Err(ConfigError::UnknownPlan {
                        rule: label,
                        plan: plan.clone(),
                    });
                }
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_validates_minimal_config() {
        let input = r#"
[destination.drive]
repo = "rclone:drive:sietch/laptop"
password = "op://sietch/restic-laptop-drive/password"

[plan.drive-hourly]
destination = "drive"
schedule = "hourly"

[[rule]]
name = "documents"
match = "glob:~/Documents/**"
action = "include"
to = ["drive-hourly"]
"#;
        let cfg = Config::from_toml(input).unwrap();
        assert_eq!(cfg.destination.len(), 1);
        assert_eq!(cfg.plan.len(), 1);
        assert_eq!(cfg.rule.len(), 1);
        assert!(cfg.rule[0].enabled);
    }

    #[test]
    fn rejects_unknown_plan_in_rule() {
        let input = r#"
[[rule]]
name = "documents"
match = "glob:~/Documents/**"
action = "include"
to = ["missing-plan"]
"#;
        let err = Config::from_toml(input).unwrap_err();
        assert!(matches!(err, ConfigError::UnknownPlan { .. }));
    }

    #[test]
    fn rejects_duplicate_rule_names() {
        let input = r#"
[[rule]]
name = "build output"
match = "name:target"
action = "exclude"

[[rule]]
name = "build output"
match = "name:node_modules"
action = "exclude"
"#;
        let err = Config::from_toml(input).unwrap_err();
        assert!(matches!(err, ConfigError::DuplicateRuleName(_)));
    }
}
