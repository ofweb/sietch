//! Builds redacted system diagnostics (`DoctorView`), both inside the live
//! daemon (`Request::Doctor`) and offline from the CLI when the daemon is not
//! answering.

use std::path::Path;

use sietch_config::Loaded;
use sietch_os::{CredsBackendStatus, probe_systemd, probe_systemd_creds, probe_tool};
use sietch_proto::{
    ConfigHealth, CredsHealth, CredsStatus, DaemonHealth, DoctorView, Failure, SystemdHealth,
    ToolCheck,
};
use sietch_types::UnixTime;

use crate::{Paths, config};

/// Collects a complete redacted diagnostic report using the current process's
/// `PATH`, binary path, systemd user session, and `systemd-creds --user`.
pub fn collect(
    paths: &Paths,
    daemon: DaemonHealth,
    loaded: Option<&Loaded>,
    config_problem: Option<Failure>,
    now: UnixTime,
) -> DoctorView {
    let binary_path = std::env::current_exe().map_or_else(
        |_| "unknown".to_owned(),
        |p| p.to_string_lossy().into_owned(),
    );
    let exe_path = Path::new(&binary_path);
    let systemd_probe = probe_systemd(&paths.home, exe_path);
    let creds_probe = probe_systemd_creds();

    let main_config = paths.config_dir.join("sietch.toml");
    let config_exists = main_config.is_file() || paths.config_dir.join("conf.d").is_dir();
    let config_health = match (loaded, config_problem) {
        (Some(loaded), None) => ConfigHealth {
            path: main_config.to_string_lossy().into_owned(),
            exists: config_exists,
            valid: true,
            problem: None,
            destinations: u32::try_from(loaded.config.destination.len()).unwrap_or(u32::MAX),
            plans: u32::try_from(loaded.config.plan.len()).unwrap_or(u32::MAX),
        },
        (_, Some(problem)) => ConfigHealth {
            path: main_config.to_string_lossy().into_owned(),
            exists: config_exists,
            valid: false,
            problem: Some(problem),
            destinations: 0,
            plans: 0,
        },
        (None, None) => ConfigHealth {
            path: main_config.to_string_lossy().into_owned(),
            exists: config_exists,
            valid: !config_exists,
            problem: None,
            destinations: 0,
            plans: 0,
        },
    };

    let uses_op = loaded.is_some_and(|l| config_uses_op(l, &paths.home));
    let tools = collect_tools(uses_op);

    DoctorView {
        checked_at: now,
        binary_path,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        daemon,
        systemd: SystemdHealth {
            available: systemd_probe.available,
            service_state: systemd_probe.service_state,
            socket_state: systemd_probe.socket_state,
            unit_exec_start: systemd_probe.unit_exec_start,
            exec_start_matches: systemd_probe.exec_start_matches,
            desktop_installed: systemd_probe.desktop_installed,
            icon_installed: systemd_probe.icon_installed,
            desktop_exec: systemd_probe.desktop_exec,
            desktop_matches: systemd_probe.desktop_matches,
            linger: systemd_probe.linger,
            linger_note: systemd_probe.linger_note,
            error: systemd_probe.error,
        },
        config: config_health,
        credentials: CredsHealth {
            backend: creds_probe.backend,
            status: match creds_probe.status {
                CredsBackendStatus::Tpm2AndHost => CredsStatus::Tpm2AndHost,
                CredsBackendStatus::HostKeyOnly => CredsStatus::HostKeyOnly,
                CredsBackendStatus::Unavailable => CredsStatus::Unavailable,
            },
            detail: creds_probe.detail,
            stderr: creds_probe.stderr,
        },
        tools,
        markdown: String::new(),
    }
    .with_markdown()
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
    let daemon = DaemonHealth {
        reachable: false,
        socket: paths.socket.to_string_lossy().into_owned(),
        uptime_secs: None,
        pid: None,
        problem: Some(problem),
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

fn collect_tools(uses_op: bool) -> Vec<ToolCheck> {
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
                path: probe.path,
                version: probe.version,
                note: probe.note,
            }
        })
        .collect()
}
