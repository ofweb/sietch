//! `sietch explain <path>`: every rule that matched a path, and what won.

use std::path::Path;

use clap::Args;
use exn::Exn;
use sietch_rules::{Explanation, RuleRef, Verdict, tilde};
use sietch_walk::Walker;

use crate::table::Table;
use crate::{CliError, Env};

#[derive(Debug, Args)]
pub struct ExplainArgs {
    /// The path to explain. Relative paths are taken from the current folder;
    /// it doesn't have to exist.
    path: String,
    /// Print JSON instead of text.
    #[arg(long)]
    json: bool,
}

/// Makes `path` absolute and normalised: `~` is the home folder, relative
/// paths start at the current folder.
pub fn absolute(path: &str, home: &str) -> Result<String, Exn<CliError>> {
    let expanded = sietch_rules::expand_home(path, home);
    let joined = if expanded.starts_with('/') {
        expanded
    } else {
        let cwd = std::env::current_dir().map_err(|err| {
            Exn::new(CliError::new(format!(
                "can't find the current folder: {err}"
            )))
        })?;
        Path::new(&cwd)
            .join(expanded)
            .to_string_lossy()
            .into_owned()
    };
    sietch_rules::normalize(&joined)
        .ok_or_else(|| Exn::new(CliError::new(format!("`{path}` isn't a path"))))
}

impl ExplainArgs {
    /// The daemon's `explain`, which the web UI uses; this command works it
    /// out here instead, so it needs no daemon.
    #[cfg(test)]
    pub fn request(&self, home: &str) -> Result<sietch_proto::Request, Exn<CliError>> {
        Ok(sietch_proto::Request::Explain {
            path: absolute(&self.path, home)?,
            files: Vec::new(),
        })
    }
}

pub fn run(env: &Env, args: &ExplainArgs) -> Result<(), Exn<CliError>> {
    let loaded = env.read_config()?.load()?;
    let engine = &loaded.engine;
    let path = absolute(&args.path, &env.home)?;
    let walker = Walker::new(engine, env.eval_context(), None);
    let chain = walker.chain(&path);
    let metas: Vec<_> = chain.iter().map(|info| info.meta()).collect();
    let explanation = engine.explain(&metas, &env.eval_context());
    let exists = chain.last().is_some_and(|info| info.exists);

    if args.json {
        #[derive(serde::Serialize)]
        struct Output<'a> {
            #[serde(flatten)]
            explanation: &'a Explanation,
            exists: bool,
        }
        return crate::print_json(&Output {
            explanation: &explanation,
            exists,
        });
    }
    print!("{}", render(&explanation, exists, &env.home));
    Ok(())
}

fn rule(rule: &RuleRef) -> String {
    rule.to_string()
}

pub fn render(x: &Explanation, exists: bool, home: &str) -> String {
    let mut out = String::new();
    let kind = x.kind.map_or("path", |k| k.as_str());
    out.push_str(&tilde(&x.path, home));
    if exists {
        out.push_str(&format!(" ({kind})\n"));
    } else {
        out.push_str(" (doesn't exist; size, age and marker matchers can't match it)\n");
    }
    out.push('\n');

    if x.matches.is_empty() {
        out.push_str("No rule matches it, so it is not selected: nothing is backed up unless a rule includes it.\n");
        return out;
    }

    out.push_str("Matching rules, in order (the last one with an action wins):\n");
    let mut table = Table::new(["#", "NAME", "ACTION", "VIA"]);
    for m in &x.matches {
        table.row([
            format!("#{}", m.rule.position),
            m.rule
                .name
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default(),
            m.action.map_or_else(|| "-".to_owned(), |a| a.to_string()),
            m.via
                .as_deref()
                .map(|v| format!("folder {}", tilde(v, home)))
                .unwrap_or_default(),
        ]);
    }
    for line in table.render().lines() {
        out.push_str("  ");
        out.push_str(line);
        out.push('\n');
    }
    out.push('\n');

    match &x.decided_by {
        Some(by) => out.push_str(&format!(
            "Verdict: {}, decided by {}\n",
            x.verdict.label(),
            rule(by)
        )),
        None => out.push_str("Verdict: not selected (no matching rule includes or excludes it)\n"),
    }
    if x.verdict == Verdict::Included {
        if x.plans.is_empty() {
            out.push_str("Plans:   none, so no plan backs it up\n");
        } else {
            let plans: Vec<String> = x
                .plans
                .iter()
                .map(|r| format!("{} ({})", r.plan, rule(&r.by)))
                .collect();
            out.push_str(&format!("Plans:   {}\n", plans.join(", ")));
        }
    }
    out
}
