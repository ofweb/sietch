//! `sietch preview`: the rules applied to the files, as a tree.

use std::time::Instant;

use clap::Args;
use exn::Exn;
use sietch_rules::{
    Engine, FileKind, Outcome, Preview, PreviewNode, State, Totals, Verdict, tilde,
};
use sietch_types::PlanId;
use sietch_walk::Walker;

use crate::explain_cmd::absolute;
use crate::{CliError, Env};

#[derive(Debug, Args)]
pub struct PreviewArgs {
    /// Folders or files to preview [default: the folders the include rules
    /// start from].
    paths: Vec<String>,
    /// Only show what goes to this plan.
    #[arg(long)]
    plan: Option<PlanId>,
    /// How many levels of folders to show below each starting folder (0 shows
    /// all). Folders decided the same way throughout are always shown as one
    /// line.
    #[arg(long, default_value_t = 4)]
    depth: usize,
    /// Print JSON instead of a tree.
    #[arg(long)]
    json: bool,
}

impl PreviewArgs {
    /// The daemon's `preview`, which the web UI uses; this command works it
    /// out here instead, so it needs no daemon.
    #[cfg(test)]
    pub fn request(&self, home: &str) -> Result<sietch_proto::Request, Exn<CliError>> {
        Ok(sietch_proto::Request::Preview {
            paths: self
                .paths
                .iter()
                .map(|p| absolute(p, home))
                .collect::<Result<_, _>>()?,
            plan: self.plan.clone(),
            files: Vec::new(),
        })
    }
}

pub fn run(env: &Env, args: &PreviewArgs) -> Result<(), Exn<CliError>> {
    let loaded = env.read_config()?.load()?;
    let engine = &loaded.engine;
    let plan = match &args.plan {
        Some(plan) => Some(engine.plan_index(plan).ok_or_else(|| {
            let known: Vec<_> = engine.plans().iter().map(PlanId::as_str).collect();
            Exn::new(CliError::new(format!(
                "there is no plan `{plan}`; plans: {}",
                if known.is_empty() {
                    "none yet".to_owned()
                } else {
                    known.join(", ")
                }
            )))
        })?),
        None => None,
    };

    let roots = engine.roots();
    let paths = if args.paths.is_empty() {
        roots.paths.clone()
    } else {
        let mut paths = args
            .paths
            .iter()
            .map(|p| absolute(p, &env.home))
            .collect::<Result<Vec<_>, _>>()?;
        paths.sort();
        paths.dedup();
        let mut outer: Vec<String> = Vec::new();
        for path in paths {
            if !outer.iter().any(|o| sietch_rules::is_within(&path, o)) {
                outer.push(path);
            }
        }
        outer
    };

    let started = Instant::now();
    let preview = Walker::new(engine, env.eval_context(), plan).preview(&paths);
    let elapsed = started.elapsed();

    if args.json {
        return crate::print_json(&preview.view(engine));
    }
    if paths.is_empty() {
        println!("No include rules start from a folder, so there is nothing to preview.");
        println!("Give a path: sietch preview ~/some/folder");
        return Ok(());
    }
    let renderer = Renderer {
        engine,
        home: &env.home,
        depth: args.depth,
    };
    print!("{}", renderer.render(&preview));
    if args.paths.is_empty() && !roots.unscoped.is_empty() {
        let rules: Vec<String> = roots.unscoped.iter().map(ToString::to_string).collect();
        println!(
            "\nRules that can match anywhere apply only inside these folders: {}",
            rules.join(", ")
        );
    }
    println!("\nWalked in {:.2} s.", elapsed.as_secs_f64());
    Ok(())
}

/// Files in one folder that were decided alike, shown as one line when a
/// folder has many.
const GROUP_FILES_OVER: usize = 8;

struct Renderer<'a> {
    engine: &'a Engine,
    home: &'a str,
    depth: usize,
}

struct Line {
    tree: String,
    state: String,
    detail: String,
}

fn count(files: u64) -> String {
    let digits = files.to_string();
    let mut out = String::new();
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (digits.len() - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    format!("{out} {}", if files == 1 { "file" } else { "files" })
}

fn amount(totals: Totals) -> String {
    format!("{}, {}", count(totals.files), totals.bytes.human())
}

impl Renderer<'_> {
    fn decision(&self, outcome: Outcome) -> String {
        let mut out = String::new();
        if let Some(by) = outcome.decided_by {
            out.push_str(&self.engine.rule_ref(by).to_string());
        }
        if outcome.verdict == Verdict::Included {
            let plans: Vec<String> = self
                .engine
                .plan_ids(outcome.plans)
                .iter()
                .map(ToString::to_string)
                .collect();
            if plans.is_empty() {
                out.push_str(" → no plan");
            } else {
                out.push_str(&format!(" → {}", plans.join(", ")));
            }
        }
        out
    }

    fn detail(&self, node: &PreviewNode) -> String {
        if let Some(error) = &node.error {
            return format!("can't read: {error}");
        }
        if node.not_walked {
            return format!("{}, not looked into", self.decision(node.outcome));
        }
        let mut parts = Vec::new();
        if let Some(outcome) = node.uniform() {
            parts.push(self.decision(outcome));
        }
        match node.state() {
            State::In if node.kind != FileKind::Dir => {
                parts.push(node.included.bytes.human());
            }
            State::In => parts.push(amount(node.included)),
            State::Partly if node.left_out.files > 0 => parts.push(format!(
                "{} in, {} left out",
                amount(node.included),
                count(node.left_out.files)
            )),
            State::Partly => parts.push(format!("{} in", amount(node.included))),
            State::Out | State::NotSelected
                if node.kind == FileKind::Dir && node.left_out.files > 0 =>
            {
                parts.push(count(node.left_out.files));
            }
            _ => {}
        }
        if node.errors > 0 && node.error.is_none() {
            parts.push(format!("{} unreadable", node.errors));
        }
        parts.retain(|p| !p.is_empty());
        parts.join("  ")
    }

    fn walk(&self, node: &PreviewNode, prefix: &str, level: usize, lines: &mut Vec<Line>) {
        let show_children = self.depth == 0 || level < self.depth;
        if node.children.is_empty() {
            return;
        }
        if !show_children {
            lines.push(Line {
                tree: format!("{prefix}└── …"),
                state: String::new(),
                detail: "deeper levels hidden; use --depth".to_owned(),
            });
            return;
        }

        let (dirs, files): (Vec<&PreviewNode>, Vec<&PreviewNode>) = node
            .children
            .iter()
            .partition(|c| c.kind == FileKind::Dir || c.error.is_some());
        let mut entries: Vec<Entry<'_>> = dirs.into_iter().map(Entry::Node).collect();
        if files.len() > GROUP_FILES_OVER {
            // Few distinct outcomes per folder, so a list beats a map here.
            let mut groups: Vec<(State, Outcome, Totals)> = Vec::new();
            for file in files {
                let key = (file.state(), file.outcome);
                let idx = match groups.iter().position(|g| (g.0, g.1) == key) {
                    Some(idx) => idx,
                    None => {
                        groups.push((key.0, key.1, Totals::default()));
                        groups.len() - 1
                    }
                };
                let totals = &mut groups[idx].2;
                totals.files += 1;
                totals.bytes = sietch_types::ByteSize::from_bytes(
                    totals.bytes.as_bytes()
                        + file.included.bytes.as_bytes()
                        + file.left_out.bytes.as_bytes(),
                );
            }
            entries.extend(
                groups
                    .into_iter()
                    .map(|(state, outcome, totals)| Entry::Group {
                        state,
                        outcome,
                        totals,
                    }),
            );
        } else {
            entries.extend(files.into_iter().map(Entry::Node));
        }

        let last = entries.len().saturating_sub(1);
        for (idx, entry) in entries.into_iter().enumerate() {
            let (branch, more) = if idx == last {
                ("└── ", "    ")
            } else {
                ("├── ", "│   ")
            };
            match entry {
                Entry::Node(child) => {
                    let name = if child.kind == FileKind::Dir {
                        format!("{}/", child.name)
                    } else {
                        child.name.clone()
                    };
                    lines.push(Line {
                        tree: format!("{prefix}{branch}{name}"),
                        state: child.state().label().to_owned(),
                        detail: self.detail(child),
                    });
                    self.walk(child, &format!("{prefix}{more}"), level + 1, lines);
                }
                Entry::Group {
                    state,
                    outcome,
                    totals,
                } => lines.push(Line {
                    tree: format!("{prefix}{branch}({})", count(totals.files)),
                    state: state.label().to_owned(),
                    detail: format!("{}  {}", self.decision(outcome), totals.bytes.human())
                        .trim()
                        .to_owned(),
                }),
            }
        }
    }

    fn render(&self, preview: &Preview) -> String {
        let mut lines = Vec::new();
        for (path, node) in &preview.roots {
            let shown = tilde(path, self.home);
            lines.push(Line {
                tree: if node.kind == FileKind::Dir {
                    format!("{shown}/")
                } else {
                    shown
                },
                state: node.state().label().to_owned(),
                detail: self.detail(node),
            });
            self.walk(node, "", 0, &mut lines);
        }
        let width = lines
            .iter()
            .map(|l| l.tree.chars().count())
            .max()
            .unwrap_or(0)
            .min(60);
        let mut out = String::new();
        for line in &lines {
            let row = format!("{:<width$}  {:<12}  {}", line.tree, line.state, line.detail);
            out.push_str(row.trim_end());
            out.push('\n');
        }

        out.push('\n');
        out.push_str(&format!("In:       {}\n", amount(preview.included)));
        let width = preview
            .plans
            .iter()
            .map(|p| p.plan.as_str().len())
            .max()
            .unwrap_or(0);
        for plan in &preview.plans {
            out.push_str(&format!(
                "  {:<width$}  {}\n",
                plan.plan.as_str(),
                amount(plan.totals)
            ));
        }
        out.push_str(&format!(
            "Left out: {} seen\n",
            count(preview.left_out.files)
        ));
        if preview.errors > 0 {
            out.push_str(&format!("Couldn't read {} paths.\n", preview.errors));
        }
        out
    }
}

enum Entry<'a> {
    Node(&'a PreviewNode),
    Group {
        state: State,
        outcome: Outcome,
        totals: Totals,
    },
}
