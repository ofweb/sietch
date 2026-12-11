//! `sietch doctor`: system health and redacted diagnostics.

use clap::Args;
use er::*;
use sietch_daemon::{Client, ClientError};
use sietch_proto::{CredsStatus, DoctorView, Request, Response, format_uptime};

use crate::client::{failure, unexpected};
use crate::{CliError, Env, print_json};

#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Print JSON instead of text.
    #[arg(long, conflicts_with = "markdown")]
    pub json: bool,
    /// Print copyable, redacted Markdown.
    #[arg(long, conflicts_with = "json")]
    pub markdown: bool,
}

impl DoctorArgs {
    pub const fn request(&self) -> Request {
        Request::Doctor
    }
}

pub fn run(env: &Env, args: &DoctorArgs) -> ErResult<(), CliError> {
    let view = match Client::new(&env.paths.socket).request(args.request(), |_| {}) {
        Ok(Response::Doctor(view)) => view,
        Ok(other) => return Err(unexpected(&other)),
        Err(ClientError::Failed(failed)) => return Err(failure(failed)),
        Err(err) => sietch_daemon::doctor::collect_offline(&env.paths, env.now, err.to_string()),
    };

    if args.json {
        return print_json(&view);
    }
    if args.markdown {
        print!("{}", view.markdown);
        return Ok(());
    }
    print_text(&view);
    Ok(())
}

fn print_text(view: &DoctorView) {
    println!("Sietch diagnostics");
    println!("  Binary:   {} (v{})", view.binary_path, view.version);
    if view.daemon.reachable {
        let uptime = view
            .daemon
            .uptime_secs
            .map(format_uptime)
            .unwrap_or_else(|| "unknown".to_owned());
        let pid = view
            .daemon
            .pid
            .map(|p| format!(" (pid {p})"))
            .unwrap_or_default();
        println!(
            "  Daemon:   reachable, uptime {uptime}{pid} ({})",
            view.daemon.socket
        );
    } else {
        let problem = view.daemon.problem.as_deref().unwrap_or("not answering");
        println!(
            "  Daemon:   unreachable ({}: {problem})",
            view.daemon.socket
        );
    }

    println!("\nLinux service & desktop");
    if view.systemd.available {
        println!(
            "  Units:    sietch.service = {}, sietch.socket = {}",
            view.systemd.service_state, view.systemd.socket_state
        );
    } else {
        let err = view
            .systemd
            .error
            .as_deref()
            .unwrap_or("systemd user session unavailable");
        println!("  systemd:  unavailable ({err})");
    }
    if let Some(exec) = &view.systemd.unit_exec_start {
        let status = match view.systemd.exec_start_matches {
            Some(true) => "matches running binary",
            Some(false) => "MISMATCH with running binary",
            None => "unknown",
        };
        println!("  Unit:     ExecStart={exec} ({status})");
    } else {
        println!("  Unit:     sietch.service not installed");
    }
    if view.systemd.desktop_installed {
        let status = match (&view.systemd.desktop_exec, view.systemd.desktop_matches) {
            (Some(exec), Some(true)) => format!("Exec={exec} (matches running binary)"),
            (Some(exec), Some(false)) => format!("Exec={exec} (MISMATCH with running binary)"),
            _ => "installed".to_owned(),
        };
        println!(
            "  Desktop:  {status}; icon {}",
            if view.systemd.icon_installed {
                "installed"
            } else {
                "missing"
            }
        );
    } else {
        println!("  Desktop:  sietch.desktop not installed");
    }
    let linger = match view.systemd.linger {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    };
    println!("  Linger:   {linger} — {}", view.systemd.linger_note);

    println!("\nConfig");
    println!("  Path:     {}", view.config.path);
    if !view.config.exists {
        println!("  Status:   not created yet (unconfigured)");
    } else if view.config.valid {
        println!(
            "  Status:   valid ({}, {})",
            crate::count(u64::from(view.config.destinations), "destination"),
            crate::count(u64::from(view.config.plans), "plan")
        );
    } else {
        let err = view
            .config
            .problem
            .as_ref()
            .map(sietch_proto::Failure::one_line)
            .unwrap_or_else(|| "invalid".to_owned());
        println!("  Status:   invalid ({err})");
    }

    println!("\nCredential store");
    let creds_state = match view.credentials.status {
        CredsStatus::Tpm2AndHost => "TPM2 + host key",
        CredsStatus::HostKeyOnly => "host-key only",
        CredsStatus::Unavailable => "unavailable",
    };
    println!(
        "  {}: {creds_state} — {}",
        view.credentials.backend, view.credentials.detail
    );
    if let Some(stderr) = &view.credentials.stderr {
        for line in stderr.lines() {
            println!("    {line}");
        }
    }

    println!("\nExternal tools on PATH");
    for tool in &view.tools {
        let tag = if tool.required {
            "required"
        } else {
            "optional"
        };
        if tool.found {
            let path = tool.path.as_deref().unwrap_or("found");
            let ver = tool
                .version
                .as_deref()
                .map(|v| format!(" ({v})"))
                .unwrap_or_default();
            println!("  {:<15} [{tag}] {path}{ver}", tool.name);
        } else {
            let note = tool
                .note
                .as_deref()
                .map(|n| format!(" — {n}"))
                .unwrap_or_default();
            println!("  {:<15} [{tag}] missing{note}", tool.name);
        }
    }
}
