//! Builds redacted system diagnostics (`DoctorView`), both inside the live
//! daemon (`Request::Doctor`) and offline from the CLI when the daemon is not
//! answering.

use std::path::Path;

use sietch_config::Loaded;
use sietch_os::{
    CredsBackendStatus, UnitState as OsUnitState, probe_systemd, probe_systemd_creds, probe_tool,
};
use sietch_proto::{
    ConfigHealth, CredsHealth, CredsStatus, DaemonHealth, DoctorView, Failure, SystemdHealth,
    ToolCheck, UnitState, redact_home,
};
use sietch_types::UnixTime;

use crate::{Paths, config};

fn map_unit_state(state: OsUnitState) -> UnitState {
    match state {
        OsUnitState::Active => UnitState::Active,
        OsUnitState::Listening => UnitState::Listening,
        OsUnitState::Inactive => UnitState::Inactive,
        OsUnitState::Failed => UnitState::Failed,
        OsUnitState::NotInstalled => UnitState::NotInstalled,
        OsUnitState::Unavailable => UnitState::Unavailable,
        OsUnitState::Other(other) => UnitState::Other(other),
    }
}

fn redact_failure(failure: Failure, home: &str) -> Failure {
    Failure {
        message: redact_home(&failure.message, home),
        causes: failure
            .causes
            .into_iter()
            .map(|c| redact_home(&c, home))
            .collect(),
    }
}

fn has_conf_d_toml(config_dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(config_dir.join("conf.d")) else {
        return false;
    };
    entries
        .flatten()
        .any(|e| e.path().extension().and_then(|s| s.to_str()) == Some("toml"))
}

/// Collects a complete redacted diagnostic report using the current process's
/// `PATH`, binary path, systemd user session, and `systemd-creds --user`.
pub fn collect(
    paths: &Paths,
    daemon: DaemonHealth,
    loaded: Option<&Loaded>,
    config_problem: Option<Failure>,
    now: UnixTime,
) -> DoctorView {
    let home = paths.home.as_str();
    let raw_binary = std::env::current_exe().map_or_else(
        |_| "unknown".to_owned(),
        |p| p.to_string_lossy().into_owned(),
    );
    let exe_path = Path::new(&raw_binary);
    let systemd_probe = probe_systemd(home, exe_path);
    let creds_probe = probe_systemd_creds();

    let daemon = match daemon {
        DaemonHealth::Reachable {
            socket,
            uptime_secs,
            pid,
        } => DaemonHealth::Reachable {
            socket: redact_home(&socket, home),
            uptime_secs,
            pid,
        },
        DaemonHealth::Unreachable { socket, problem } => DaemonHealth::Unreachable {
            socket: redact_home(&socket, home),
            problem: redact_home(&problem, home),
        },
    };

    let main_config = paths.config_dir.join("sietch.toml");
    let config_path = redact_home(&main_config.to_string_lossy(), home);
    let config_exists = main_config.is_file() || has_conf_d_toml(&paths.config_dir);
    let config_health = match (loaded, config_problem) {
        (Some(loaded), None) if config_exists => ConfigHealth::Valid {
            path: config_path,
            destinations: u32::try_from(loaded.config.destination.len()).unwrap_or(u32::MAX),
            plans: u32::try_from(loaded.config.plan.len()).unwrap_or(u32::MAX),
        },
        (_, Some(problem)) => ConfigHealth::Invalid {
            path: config_path,
            problem: redact_failure(problem, home),
        },
        (Some(loaded), None) => {
            if loaded.config.destination.is_empty() && loaded.config.plan.is_empty() {
                ConfigHealth::Unconfigured { path: config_path }
            } else {
                ConfigHealth::Valid {
                    path: config_path,
                    destinations: u32::try_from(loaded.config.destination.len())
                        .unwrap_or(u32::MAX),
                    plans: u32::try_from(loaded.config.plan.len()).unwrap_or(u32::MAX),
                }
            }
        }
        (None, None) => ConfigHealth::Unconfigured { path: config_path },
    };

    let uses_op = loaded.is_some_and(|l| config_uses_op(l, home));
    let tools = collect_tools(uses_op, home);

    DoctorView::new(
        now,
        redact_home(&raw_binary, home),
        env!("CARGO_PKG_VERSION").to_owned(),
        daemon,
        SystemdHealth {
            available: systemd_probe.available,
            service_state: map_unit_state(systemd_probe.service_state),
            socket_state: map_unit_state(systemd_probe.socket_state),
            unit_exec_start: systemd_probe.unit_exec_start.map(|p| redact_home(&p, home)),
            exec_start_matches: systemd_probe.exec_start_matches,
            desktop_installed: systemd_probe.desktop_installed,
            icon_installed: systemd_probe.icon_installed,
            desktop_exec: systemd_probe.desktop_exec.map(|p| redact_home(&p, home)),
            desktop_matches: systemd_probe.desktop_matches,
            linger: systemd_probe.linger,
            linger_note: redact_home(&systemd_probe.linger_note, home),
            error: systemd_probe.error.map(|e| redact_home(&e, home)),
        },
        config_health,
        CredsHealth {
            backend: creds_probe.backend,
            status: match creds_probe.status {
                CredsBackendStatus::Tpm2AndHost => CredsStatus::Tpm2AndHost,
                CredsBackendStatus::HostKeyOnly => CredsStatus::HostKeyOnly,
                CredsBackendStatus::Unavailable => CredsStatus::Unavailable,
            },
            detail: redact_home(&creds_probe.detail, home),
            stderr: creds_probe.stderr.map(|s| redact_home(&s, home)),
        },
        tools,
    )
}

/// Collects diagnostics locally when the daemon isn't reachable on its socket.
pub fn collect_offline(paths: &Paths, now: UnixTime, problem: String) -> DoctorView {
    let (loaded, config_problem) = match config::read_sources(&paths.config_dir, &paths.home) {
        Ok(files) if !files.is_empty() => {
            match config::load(&paths.config_dir, &paths.home, &files, None) {
                Ok(loaded) => (Some(loaded), None),
                Err(err) => (None, Some(err)),
            }
        }
        Ok(_) => (None, None),
        Err(err) => (None, Some(err)),
    };
    let daemon = DaemonHealth::Unreachable {
        socket: paths.socket.to_string_lossy().into_owned(),
        problem,
    };
    collect(paths, daemon, loaded.as_ref(), config_problem, now)
}

fn config_uses_op(loaded: &Loaded, home: &str) -> bool {
    for dest in loaded.config.destination.values() {
        if dest
            .password
            .as_ref()
            .is_some_and(|secret| secret.scheme() == "op")
        {
            return true;
        }
        if let Ok(storage) = dest.storage(home)
            && storage.secrets().iter().any(|s| s.scheme() == "op")
        {
            return true;
        }
    }
    for plan in loaded.config.plan.values() {
        if let Some(sietch_config::Ping::Secret(secret)) = &plan.ping
            && secret.scheme() == "op"
        {
            return true;
        }
    }
    false
}

fn collect_tools(uses_op: bool, home: &str) -> Vec<ToolCheck> {
    let specs: [(&str, &[&str], bool, &str); 5] = [
        (
            "systemctl",
            &["--version"],
            cfg!(target_os = "linux"),
            "manages the Linux user service",
        ),
        (
            "journalctl",
            &["--version"],
            false,
            "reads daemon logs for `sietch daemon logs`",
        ),
        (
            "systemd-creds",
            &["--version"],
            false,
            "seals credentials in the Linux OS credential store",
        ),
        (
            "xdg-open",
            &["--version"],
            false,
            "opens the web UI in a desktop browser",
        ),
        (
            "op",
            &["--version"],
            uses_op,
            "1Password CLI for `op://` secret references",
        ),
    ];
    specs
        .into_iter()
        .map(|(name, args, required, note)| {
            let probe = probe_tool(name, args, required, Some(note));
            ToolCheck {
                name: probe.name,
                required: probe.required,
                found: probe.found,
                path: probe.path.map(|p| redact_home(&p, home)),
                version: probe.version,
                note: probe.note,
            }
        })
        .collect()
}
