//! `sietch rules ...`: list, reorder, enable and disable rules.

use clap::{Args, Subcommand};
use exn::{Exn, ResultExt};
use serde::Serialize;
use sietch_config::{Loaded, RuleOrigin};
use sietch_rules::{Action, Attributes, RuleSpec};
use sietch_types::{PlanId, RuleName};

use crate::files::{self, ConfigFiles};
use crate::table::Table;
use crate::{CliError, Env};

#[derive(Debug, Subcommand)]
pub enum RulesCommand {
    /// List the rules in evaluation order (the last match wins).
    Ls {
        /// Print JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Move a rule to another position.
    Mv(MvArgs),
    /// Enable a rule.
    Enable {
        /// Position (`6` or `#6`) or name.
        rule: String,
    },
    /// Disable a rule. It keeps its position but matches nothing.
    Disable {
        /// Position (`6` or `#6`) or name.
        rule: String,
    },
}

#[derive(Debug, Args)]
#[command(group = clap::ArgGroup::new("where").required(true))]
pub struct MvArgs {
    /// Position (`6` or `#6`) or name of the rule to move.
    rule: String,
    /// The position it should end up at.
    #[arg(group = "where")]
    position: Option<String>,
    /// One position up (earlier, so later rules win over it).
    #[arg(long, group = "where")]
    up: bool,
    /// One position down (later, so it wins over more rules).
    #[arg(long, group = "where")]
    down: bool,
    /// To the first position.
    #[arg(long, group = "where")]
    top: bool,
    /// To the last position.
    #[arg(long, group = "where")]
    bottom: bool,
}

pub fn run(env: &Env, command: RulesCommand) -> Result<(), Exn<CliError>> {
    let files = env.read_config()?;
    match command {
        RulesCommand::Ls { json } => {
            let loaded = files.load()?;
            list(&loaded, json)
        }
        RulesCommand::Mv(args) => mv(&files, &args),
        RulesCommand::Enable { rule } => set_enabled(&files, &rule, true),
        RulesCommand::Disable { rule } => set_enabled(&files, &rule, false),
    }
}

/// Finds a rule by position (`6`, `#6`) or name. Returns its index.
pub fn find_rule(rules: &[RuleSpec], selector: &str) -> Result<usize, Exn<CliError>> {
    let digits = selector.strip_prefix('#').unwrap_or(selector);
    if let Ok(position) = digits.parse::<usize>() {
        if position == 0 || position > rules.len() {
            exn::bail!(CliError::new(format!(
                "there is no rule #{position}; positions go from 1 to {}",
                rules.len()
            )));
        }
        return Ok(position - 1);
    }
    rules
        .iter()
        .position(|r| r.name.as_ref().is_some_and(|n| n.as_str() == selector))
        .ok_or_else(|| Exn::new(CliError::new(format!("no rule is named `{selector}`"))))
}

pub fn label(rules: &[RuleSpec], idx: usize) -> String {
    match &rules[idx].name {
        Some(name) => format!("#{} `{name}`", idx + 1),
        None => format!("#{}", idx + 1),
    }
}

fn routing(rule: &RuleSpec) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(to) = &rule.to {
        parts.push(join(to));
    }
    parts.extend(rule.to_add.iter().map(|p| format!("+{p}")));
    parts.extend(rule.to_remove.iter().map(|p| format!("-{p}")));
    parts.join(" ")
}

fn join(plans: &[PlanId]) -> String {
    plans
        .iter()
        .map(PlanId::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Serialize)]
struct RuleRow<'a> {
    position: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a RuleName>,
    enabled: bool,
    #[serde(rename = "match")]
    matcher: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    action: Option<Action>,
    #[serde(skip_serializing_if = "Option::is_none")]
    to: Option<&'a Vec<PlanId>>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    to_add: &'a [PlanId],
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    to_remove: &'a [PlanId],
    #[serde(skip_serializing_if = "Attributes::is_empty")]
    set: &'a Attributes,
    origin: &'a RuleOrigin,
}

fn list(loaded: &Loaded, json: bool) -> Result<(), Exn<CliError>> {
    let rules = &loaded.config.rule;
    if json {
        let rows: Vec<RuleRow<'_>> = rules
            .iter()
            .zip(&loaded.rule_origins)
            .enumerate()
            .map(|(idx, (rule, origin))| RuleRow {
                position: idx + 1,
                name: rule.name.as_ref(),
                enabled: rule.enabled,
                matcher: rule.matcher.to_string(),
                action: rule.action,
                to: rule.to.as_ref(),
                to_add: &rule.to_add,
                to_remove: &rule.to_remove,
                set: &rule.set,
                origin,
            })
            .collect();
        return crate::print_json(&rows);
    }
    if rules.is_empty() {
        println!("No rules yet, so nothing is selected. Add `[[rule]]` entries to sietch.toml.");
        return Ok(());
    }
    let mut table = Table::new(["#", "NAME", "ACTION", "MATCH", "PLANS", "SETS", "WHERE"]);
    for (idx, (rule, origin)) in rules.iter().zip(&loaded.rule_origins).enumerate() {
        let action = rule.action.map_or("-", Action::as_str);
        let action = if rule.enabled {
            action.to_owned()
        } else {
            format!("{action} (off)")
        };
        let mut sets = Vec::new();
        if let Some(hooks) = &rule.set.hooks {
            sets.push(format!("hooks={hooks}"));
        }
        if let Some(retention) = &rule.set.retention {
            sets.push(format!("retention={retention}"));
        }
        table.row([
            (idx + 1).to_string(),
            rule.name
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default(),
            action,
            rule.matcher.to_string(),
            routing(rule),
            sets.join(" "),
            origin.at.to_string(),
        ]);
    }
    print!("{}", table.render());
    Ok(())
}

/// Writes `new_text` over the file at `origin` if the whole config is still
/// valid with it.
fn write_checked(
    files: &ConfigFiles,
    origin: &RuleOrigin,
    new_text: &str,
) -> Result<(), Exn<CliError>> {
    let path = files
        .path_named(&origin.at.file)
        .ok_or_else(|| Exn::new(CliError::new("the rule's file has gone away")))?;
    files
        .load_with(Some((path, new_text)))
        .or_raise(|| CliError::new("not saved: the change would break the config"))?;
    files::write_atomic(path, new_text, &files.home)
}

fn mv(files: &ConfigFiles, args: &MvArgs) -> Result<(), Exn<CliError>> {
    let loaded = files.load()?;
    let rules = &loaded.config.rule;
    let from = find_rule(rules, &args.rule)?;
    let last = rules.len() - 1;
    let to = if args.up {
        from.saturating_sub(1)
    } else if args.down {
        (from + 1).min(last)
    } else if args.top {
        0
    } else if args.bottom {
        last
    } else {
        let wanted = args.position.as_deref().unwrap_or_default();
        let digits = wanted.strip_prefix('#').unwrap_or(wanted);
        match digits.parse::<usize>() {
            Ok(position) if (1..=rules.len()).contains(&position) => position - 1,
            _ => exn::bail!(CliError::new(format!(
                "`{wanted}` isn't a position; use a number from 1 to {}",
                rules.len()
            ))),
        }
    };
    let what = label(rules, from);
    let origin = &loaded.rule_origins[from];
    // Rules only move within their file, so the top and bottom are the file's.
    let same_file: Vec<usize> = loaded
        .rule_origins
        .iter()
        .enumerate()
        .filter(|(_, o)| o.at.file == origin.at.file)
        .map(|(i, _)| i)
        .collect();
    let first = same_file.first().copied().unwrap_or(from);
    let last_here = same_file.last().copied().unwrap_or(from);
    let to = if args.top || args.bottom {
        to.clamp(first, last_here)
    } else {
        to
    };
    if from == to {
        println!("{what} is already at #{}.", to + 1);
        return Ok(());
    }

    let target = &loaded.rule_origins[to];
    if target.at.file != origin.at.file {
        exn::bail!(CliError::new(format!(
            "{what} is in {}, so it can only move within that file (#{} to #{}); position #{} is in {}",
            origin.at.file,
            first + 1,
            last_here + 1,
            to + 1,
            target.at.file,
        )));
    }

    let path = files
        .path_named(&origin.at.file)
        .ok_or_else(|| Exn::new(CliError::new("the rule's file has gone away")))?;
    let text = files.text_of(path).unwrap_or_default();
    let new_text = sietch_config::move_rule(text, origin.index_in_file, target.index_in_file)
        .or_raise(|| CliError::new(format!("can't edit {}", origin.at.file)))?;
    write_checked(files, origin, &new_text)?;
    println!("Moved {what} to #{}.", to + 1);
    Ok(())
}

fn set_enabled(files: &ConfigFiles, selector: &str, enabled: bool) -> Result<(), Exn<CliError>> {
    let loaded = files.load()?;
    let rules = &loaded.config.rule;
    let idx = find_rule(rules, selector)?;
    let what = label(rules, idx);
    let state = if enabled { "enabled" } else { "disabled" };
    if rules[idx].enabled == enabled {
        println!("{what} is already {state}.");
        return Ok(());
    }
    let origin = &loaded.rule_origins[idx];
    let path = files
        .path_named(&origin.at.file)
        .ok_or_else(|| Exn::new(CliError::new("the rule's file has gone away")))?;
    let text = files.text_of(path).unwrap_or_default();
    let new_text = sietch_config::set_rule_enabled(text, origin.index_in_file, enabled)
        .or_raise(|| CliError::new(format!("can't edit {}", origin.at.file)))?;
    write_checked(files, origin, &new_text)?;
    println!("{what} is now {state}.");
    Ok(())
}
