//! `sietch daemon`: run the daemon, or install it as a systemd user service.

use std::path::Path;

use clap::{Args, Subcommand};
use exn::{Exn, ResultExt};

use crate::{CliError, Env};

#[derive(Debug, Args)]
pub struct DaemonArgs {
    #[command(subcommand)]
    pub command: Option<DaemonCommand>,
}

#[derive(Debug, Subcommand)]
pub enum DaemonCommand {
    /// Run the daemon in the foreground (what systemd runs).
    Run,
    /// Write systemd user units that start the daemon when it's first
    /// needed, and say how to enable them.
    Install,
}

const SOCKET_UNIT: &str = include_str!("../../../dist/systemd/sietch.socket");
const SERVICE_UNIT: &str = include_str!("../../../dist/systemd/sietch.service");

pub fn run(env: &Env, args: &DaemonArgs) -> Result<(), Exn<CliError>> {
    match args.command.as_ref().unwrap_or(&DaemonCommand::Run) {
        DaemonCommand::Run => sietch_daemon::run(env.paths.clone()).map_err(crate::client::exn),
        DaemonCommand::Install => install(env),
    }
}

fn install(env: &Env) -> Result<(), Exn<CliError>> {
    let exe = std::env::current_exe()
        .or_raise(|| CliError::new("can't find the sietch binary to point the service at"))?;
    let dir = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map_or_else(
            || Path::new(&env.home).join(".config"),
            std::path::PathBuf::from,
        )
        .join("systemd/user");
    std::fs::create_dir_all(&dir)
        .or_raise(|| CliError::new(format!("can't create {}", dir.display())))?;
    let service = SERVICE_UNIT.replace("/usr/bin/sietch", &exe.to_string_lossy());
    for (name, text) in [("sietch.socket", SOCKET_UNIT), ("sietch.service", &service)] {
        let path = dir.join(name);
        std::fs::write(&path, text)
            .or_raise(|| CliError::new(format!("can't write {}", path.display())))?;
        println!("Wrote {}", crate::files::display(&path, &env.home));
    }
    println!(
        "\nStart it now, and whenever you log in:\n  systemctl --user daemon-reload\n  \
         systemctl --user enable --now sietch.socket sietch.service\n\nTo back up while you're logged out \
         too:\n  loginctl enable-linger"
    );
    Ok(())
}
