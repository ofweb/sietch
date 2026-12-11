//! `sietch daemon`: run, install, and control the Linux systemd user service.

use std::process::Command;

use clap::{Args, Subcommand};
use er::*;
use sietch_os::{
    CommandReport, applications_dir, icons_dir, render_desktop_entry, render_service_unit,
    run_command, systemd_user_dir,
};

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
    /// Write systemd user units, desktop menu entry, and icon, then enable
    /// and start the service (unless `--no-start` is passed).
    Install(InstallArgs),
    /// Start the systemd user socket and service.
    Start,
    /// Stop the systemd user service and socket.
    Stop,
    /// Restart the systemd user service.
    Restart,
    /// Show systemd user service and socket status.
    Status,
    /// Show recent daemon logs from the systemd journal.
    Logs(LogsArgs),
}

#[derive(Debug, Args)]
pub struct InstallArgs {
    /// Write unit and desktop files without reloading, enabling, or starting
    /// systemd services.
    #[arg(long)]
    pub no_start: bool,
}

#[derive(Debug, Args)]
pub struct LogsArgs {
    /// Number of recent journal lines to show.
    #[arg(short = 'n', long, default_value_t = 50)]
    pub lines: usize,
    /// Follow new log entries as they arrive.
    #[arg(short = 'f', long)]
    pub follow: bool,
}

const SOCKET_UNIT: &str = include_str!("../../../dist/systemd/sietch.socket");
const SERVICE_UNIT: &str = include_str!("../../../dist/systemd/sietch.service");
const DESKTOP_ENTRY: &str = include_str!("../../../dist/desktop/sietch.desktop");
const ICON_SVG: &str = include_str!("../../../dist/desktop/sietch.svg");

pub fn run(env: &Env, args: &DaemonArgs) -> ErResult<(), CliError> {
    match args.command.as_ref().unwrap_or(&DaemonCommand::Run) {
        DaemonCommand::Run => sietch_daemon::run(env.paths.clone()).map_err(crate::client::failure),
        DaemonCommand::Install(install_args) => {
            install_units_and_desktop(env, !install_args.no_start)
        }
        DaemonCommand::Start => {
            run_systemctl(&["--user", "start", "sietch.socket", "sietch.service"])
        }
        DaemonCommand::Stop => {
            run_systemctl(&["--user", "stop", "sietch.socket", "sietch.service"])
        }
        DaemonCommand::Restart => run_systemctl(&["--user", "restart", "sietch.service"]),
        DaemonCommand::Status => status(),
        DaemonCommand::Logs(logs_args) => logs(logs_args),
    }
}

/// Writes systemd user units, the `.desktop` menu entry, and the SVG icon.
/// When `start` is true, reloads systemd and enables+starts the socket and
/// service, printing every command and its output.
pub fn install_units_and_desktop(env: &Env, start: bool) -> ErResult<(), CliError> {
    write_install_files(env)?;
    if !start {
        println!(
            "\nFiles written (--no-start). Start the daemon when ready:\n  \
             systemctl --user daemon-reload\n  \
             systemctl --user enable --now sietch.socket sietch.service\n\n\
             To back up while you're logged out too (optional, not changed automatically):\n  \
             loginctl enable-linger"
        );
        return Ok(());
    }
    run_systemctl(&["--user", "daemon-reload"])?;
    run_systemctl(&[
        "--user",
        "enable",
        "--now",
        "sietch.socket",
        "sietch.service",
    ])?;
    println!(
        "\nsietch is installed and running. Scheduled backups run while you're logged in;\n\
         to also back up while logged out, run `loginctl enable-linger`."
    );
    Ok(())
}

/// Writes `sietch.socket`, `sietch.service`, `sietch.desktop`, and `sietch.svg`
/// pointing at the currently running `sietch` binary.
pub fn write_install_files(env: &Env) -> ErResult<(), CliError> {
    let exe = std::env::current_exe()
        .er(|| CliError::new("can't find the sietch binary to point the service at"))?;
    let unit_dir = systemd_user_dir(&env.home);
    let app_dir = applications_dir(&env.home);
    let icon_dir = icons_dir(&env.home);
    for dir in [&unit_dir, &app_dir, &icon_dir] {
        std::fs::create_dir_all(dir)
            .er(|| CliError::new(format!("can't create {}", dir.display())))?;
    }

    let service = render_service_unit(SERVICE_UNIT, &exe);
    let desktop = render_desktop_entry(DESKTOP_ENTRY, &exe);
    let files = [
        (unit_dir.join("sietch.socket"), SOCKET_UNIT),
        (unit_dir.join("sietch.service"), service.as_str()),
        (app_dir.join("sietch.desktop"), desktop.as_str()),
        (icon_dir.join("sietch.svg"), ICON_SVG),
    ];
    for (path, text) in files {
        std::fs::write(&path, text)
            .er(|| CliError::new(format!("can't write {}", path.display())))?;
        println!("Wrote {}", crate::files::display(&path, &env.home));
    }
    Ok(())
}

/// Runs `systemctl <args>`, printing the exact command and its output.
pub fn run_systemctl(args: &[&str]) -> ErResult<(), CliError> {
    let report = exec_and_print("systemctl", args)?;
    if report.success {
        Ok(())
    } else {
        let code = report.code.map_or_else(
            || "terminated by signal".to_owned(),
            |c| format!("exit code {c}"),
        );
        Err(er_new!(CliError::new(format!(
            "`{}` failed ({code})",
            report.display_command()
        ))))
    }
}

fn exec_and_print(program: &str, args: &[&str]) -> ErResult<CommandReport, CliError> {
    println!("$ {program} {}", args.join(" "));
    let report = run_command(program, args)
        .er(|| CliError::new(format!("couldn't run `{program}` (is systemd installed?)")))?;
    if !report.stdout.is_empty() {
        print!("{}", report.stdout);
        if !report.stdout.ends_with('\n') {
            println!();
        }
    }
    if !report.stderr.is_empty() {
        eprint!("{}", report.stderr);
        if !report.stderr.ends_with('\n') {
            eprintln!();
        }
    }
    Ok(report)
}

fn status() -> ErResult<(), CliError> {
    let report = exec_and_print(
        "systemctl",
        &[
            "--user",
            "status",
            "--no-pager",
            "sietch.socket",
            "sietch.service",
        ],
    )?;
    // `systemctl status` exits 3 for inactive units and 4 for missing units;
    // those are valid status reports, while exit 1 indicates a bus/systemd error.
    if report.success || matches!(report.code, Some(3 | 4)) {
        Ok(())
    } else {
        Err(er_new!(CliError::new(format!(
            "`{}` failed",
            report.display_command()
        ))))
    }
}

fn logs(args: &LogsArgs) -> ErResult<(), CliError> {
    let lines = args.lines.to_string();
    if args.follow {
        let status = Command::new("journalctl")
            .args(["--user", "-u", "sietch.service", "-n", &lines, "-f"])
            .status()
            .er(|| CliError::new("couldn't run `journalctl`"))?;
        if status.success() {
            return Ok(());
        }
        return Err(er_new!(CliError::new(format!(
            "`journalctl` exited with {status}"
        ))));
    }
    let report = run_command(
        "journalctl",
        &["--user", "-u", "sietch.service", "-n", &lines, "--no-pager"],
    )
    .er(|| CliError::new("couldn't run `journalctl`"))?;
    if !report.stdout.is_empty() {
        print!("{}", report.stdout);
    }
    if !report.stderr.is_empty() {
        eprint!("{}", report.stderr);
    }
    if report.success {
        Ok(())
    } else {
        Err(er_new!(CliError::new("`journalctl` failed")))
    }
}
