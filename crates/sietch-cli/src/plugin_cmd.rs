//! `sietch plugin`: manage shipped and third-party WASM plugins, capability
//! grants, embedded setup guides, and live sandboxed tests (B-0004).

use std::collections::BTreeMap;

use clap::{Args, Subcommand};
use er::*;
use sietch_proto::{PluginView, Request, Response};
use sietch_types::PluginId;

use crate::client::{answer, unexpected};
use crate::table::Table;
use crate::{CliError, Env};

#[derive(Debug, Subcommand)]
pub enum PluginCommand {
    /// List shipped and installed third-party plugins with their capability status.
    Ls(LsArgs),
    /// Install a third-party plugin from a pinned git URL (`git+https://...#<tag-or-commit>`).
    Install(InstallArgs),
    /// Load a local third-party plugin directory for development.
    Dev(DevArgs),
    /// Enable a plugin and record its explicitly approved capability grants.
    Enable(EnableArgs),
    /// Disable a plugin without removing it from the binary or disk.
    Disable(DisableArgs),
    /// Update an installed third-party plugin from its pinned source.
    Update(UpdateArgs),
    /// Remove an installed third-party plugin.
    Rm(RmArgs),
    /// Print a plugin's embedded Markdown setup guide.
    Guide(GuideArgs),
    /// Run a live sandboxed health test on a plugin with host-captured diagnostics.
    Test(TestArgs),
}

#[derive(Debug, Args)]
pub struct LsArgs {
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct InstallArgs {
    /// Pinned git URL (`git+https://...#<tag-or-commit>`).
    pub source: String,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct DevArgs {
    /// Local directory containing `plugin.toml` and its compiled `.wasm` module.
    pub dir: String,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct EnableArgs {
    /// Plugin id (for example `b2`, `1password`, or an installed third-party plugin).
    pub plugin: PluginId,
    /// Explicitly approve the plugin's requested capabilities.
    #[arg(long)]
    pub approve: bool,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct DisableArgs {
    /// Plugin id to disable.
    pub plugin: PluginId,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct UpdateArgs {
    /// Installed third-party plugin id to update.
    pub plugin: PluginId,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct RmArgs {
    /// Installed third-party plugin id to remove.
    pub plugin: PluginId,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct GuideArgs {
    /// Plugin id (`b2`, `1password`, `gdrive`, `ntfy`, `local`, or third-party).
    pub plugin: PluginId,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct TestArgs {
    /// Plugin id to test.
    pub plugin: PluginId,
    /// Plugin setting passed as `key=value` (repeatable).
    #[arg(long = "set", value_name = "KEY=VALUE")]
    pub set: Vec<String>,
    /// Print full host-captured redacted debug logs.
    #[arg(long, short)]
    pub verbose: bool,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

impl TestArgs {
    fn settings(&self) -> BTreeMap<String, String> {
        let mut map = BTreeMap::new();
        for pair in &self.set {
            if let Some((k, v)) = pair.split_once('=') {
                map.insert(k.trim().to_owned(), v.trim().to_owned());
            }
        }
        map
    }
}

impl PluginCommand {
    pub fn request(&self) -> Request {
        match self {
            Self::Ls(_) => Request::PluginList,
            Self::Install(args) => Request::PluginInstall {
                source: args.source.clone(),
                dev: false,
            },
            Self::Dev(args) => Request::PluginInstall {
                source: args.dir.clone(),
                dev: true,
            },
            Self::Enable(args) => Request::PluginEnable {
                plugin: args.plugin.clone(),
                approve_grants: args.approve,
                expected_grants: None,
            },
            Self::Disable(args) => Request::PluginDisable {
                plugin: args.plugin.clone(),
            },
            Self::Update(args) => Request::PluginUpdate {
                plugin: args.plugin.clone(),
            },
            Self::Rm(args) => Request::PluginRemove {
                plugin: args.plugin.clone(),
            },
            Self::Guide(args) => Request::PluginGuide {
                plugin: args.plugin.clone(),
            },
            Self::Test(args) => Request::PluginTest {
                plugin: args.plugin.clone(),
                settings: args.settings(),
            },
        }
    }

    fn json(&self) -> bool {
        match self {
            Self::Ls(a) => a.json,
            Self::Install(a) => a.json,
            Self::Dev(a) => a.json,
            Self::Enable(a) => a.json,
            Self::Disable(a) => a.json,
            Self::Update(a) => a.json,
            Self::Rm(a) => a.json,
            Self::Guide(a) => a.json,
            Self::Test(a) => a.json,
        }
    }
}

pub fn run(env: &Env, command: &PluginCommand) -> ErResult<(), CliError> {
    let response = answer(env, command.request())?;
    if command.json() {
        return crate::print_json(&response);
    }

    match (&response, command) {
        (Response::Plugins(view), PluginCommand::Ls(_)) => {
            let mut table = Table::new(["ID", "KIND", "ORIGIN", "STATUS", "SUMMARY"]);
            for plugin in &view.plugins {
                let status = if plugin.needs_consent && !plugin.pending_expanded.is_empty() {
                    "needs approval"
                } else if plugin.needs_consent {
                    "awaiting consent"
                } else if plugin.enabled {
                    "enabled"
                } else {
                    "disabled"
                };
                table.row([
                    plugin.id.to_string(),
                    plugin.kind.as_str().to_owned(),
                    if plugin.shipped {
                        "shipped".to_owned()
                    } else {
                        "third-party".to_owned()
                    },
                    status.to_owned(),
                    plugin.summary.clone(),
                ]);
            }
            print!("{}", table.render());
        }
        (Response::PluginUpdated(view), PluginCommand::Install(_) | PluginCommand::Dev(_)) => {
            println!(
                "Installed `{}` ({} v{}, {}).",
                view.plugin.id,
                view.plugin.name,
                view.plugin.version,
                view.plugin.kind.as_str()
            );
            print_capabilities(&view.plugin);
            println!(
                "Not enabled yet: review its capabilities and run `sietch plugin enable {} --approve`.",
                view.plugin.id
            );
        }
        (Response::PluginUpdated(view), PluginCommand::Enable(_)) => {
            println!(
                "Enabled plugin `{}` ({}).",
                view.plugin.id, view.plugin.name
            );
        }
        (Response::PluginUpdated(view), PluginCommand::Disable(_)) => {
            println!(
                "Disabled plugin `{}` ({}).",
                view.plugin.id, view.plugin.name
            );
        }
        (Response::PluginUpdated(view), PluginCommand::Update(_)) => {
            println!(
                "Updated plugin `{}` to v{}.",
                view.plugin.id, view.plugin.version
            );
            if !view.expanded.is_empty() {
                println!(
                    "Blocked until approved: this update requests new capabilities ({}).",
                    view.expanded.join(", ")
                );
                println!(
                    "Run `sietch plugin enable {} --approve` after reviewing.",
                    view.plugin.id
                );
            }
        }
        (Response::PluginRemoved { plugin, .. }, PluginCommand::Rm(_)) => {
            println!("Removed third-party plugin `{plugin}`.");
        }
        (Response::PluginGuide(guide), PluginCommand::Guide(_)) => {
            print!("{}", guide.markdown);
        }
        (Response::PluginTest(test), PluginCommand::Test(args)) => {
            println!("{}: {}", test.plugin, test.summary);
            if test.add_only == Some(true) {
                println!("  protection: Add-only (protected against ransomware)");
            }
            if let Some(warning) = &test.warning {
                println!("  warning: {warning}");
            }
            if let Some(denied) = &test.capability_denied {
                println!("  capability denied: {denied}");
            }
            if args.verbose {
                println!("\n{}", test.markdown);
            }
            if !test.ok {
                return Err(er_new!(CliError::new(test.summary.clone())));
            }
        }
        _ => return Err(unexpected(&response)),
    }
    Ok(())
}

fn print_capabilities(plugin: &PluginView) {
    let caps = &plugin.requested;
    if caps.http.is_empty()
        && caps.command.is_empty()
        && caps.secrets.is_empty()
        && caps.files.is_empty()
        && caps.sign_in.is_none()
    {
        println!("Requested capabilities: none");
        return;
    }
    println!("Requested capabilities:");
    for req in &caps.http {
        println!("  http: {} — {}", req.target, req.reason);
    }
    for req in &caps.command {
        println!("  command: {} — {}", req.target, req.reason);
    }
    for req in &caps.secrets {
        println!("  secrets: {} — {}", req.target, req.reason);
    }
    for req in &caps.files {
        println!("  files: {} — {}", req.target, req.reason);
    }
    if let Some(reason) = &caps.sign_in {
        println!("  sign-in: {reason}");
    }
}
