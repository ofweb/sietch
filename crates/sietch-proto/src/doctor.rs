//! System health and redacted diagnostic reports (`sietch doctor` and the UI
//! Diagnostics panel).

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use sietch_types::UnixTime;

use crate::Failure;

/// Redacted system health report returned by `Request::Doctor` (and built
/// locally by `sietch doctor` when the daemon is unreachable).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DoctorView {
    pub checked_at: UnixTime,
    pub binary_path: String,
    pub version: String,
    pub daemon: DaemonHealth,
    pub systemd: SystemdHealth,
    pub config: ConfigHealth,
    pub credentials: CredsHealth,
    pub tools: Vec<ToolCheck>,
    /// Copyable, redacted Markdown rendering of this report.
    pub markdown: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DaemonHealth {
    pub reachable: bool,
    pub socket: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uptime_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SystemdHealth {
    /// Whether `systemctl --user` is available on this host.
    pub available: bool,
    /// `active`, `inactive`, `failed`, `not-installed`, `unavailable`, ...
    pub service_state: String,
    /// `active`, `listening`, `inactive`, `failed`, `not-installed`, `unavailable`, ...
    pub socket_state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit_exec_start: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec_start_matches: Option<bool>,
    pub desktop_installed: bool,
    pub icon_installed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_exec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_matches: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linger: Option<bool>,
    pub linger_note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ConfigHealth {
    pub path: String,
    pub exists: bool,
    pub valid: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<Failure>,
    pub destinations: u32,
    pub plans: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum CredsStatus {
    Tpm2AndHost,
    HostKeyOnly,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CredsHealth {
    pub backend: String,
    pub status: CredsStatus,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stderr: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ToolCheck {
    pub name: String,
    pub required: bool,
    pub found: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl DoctorView {
    /// Populates `self.markdown` from the structured fields.
    #[must_use]
    pub fn with_markdown(mut self) -> Self {
        self.markdown = self.format_markdown();
        self
    }

    /// Formats a redacted, copyable Markdown summary suitable for bug reports.
    pub fn format_markdown(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "## Sietch Diagnostics");
        let _ = writeln!(out);
        let _ = writeln!(out, "- **Version:** `{}`", self.version);
        let _ = writeln!(out, "- **Binary:** `{}`", self.binary_path);
        let _ = writeln!(
            out,
            "- **Daemon:** {}",
            if self.daemon.reachable {
                let uptime = self
                    .daemon
                    .uptime_secs
                    .map(format_uptime)
                    .unwrap_or_else(|| "unknown".to_owned());
                let pid = self
                    .daemon
                    .pid
                    .map(|p| format!(", pid {p}"))
                    .unwrap_or_default();
                format!(
                    "reachable (uptime {uptime}{pid}, socket `{}`)",
                    self.daemon.socket
                )
            } else {
                let problem = self.daemon.problem.as_deref().unwrap_or("not answering");
                format!("unreachable (`{}`: {problem})", self.daemon.socket)
            }
        );

        let _ = writeln!(out);
        let _ = writeln!(out, "### Linux service & desktop");
        let _ = writeln!(
            out,
            "- **systemd user:** {}",
            if self.systemd.available {
                "available"
            } else {
                "unavailable"
            }
        );
        let _ = writeln!(
            out,
            "- **Units:** `sietch.service` = `{}`, `sietch.socket` = `{}`",
            self.systemd.service_state, self.systemd.socket_state
        );
        if let Some(exec) = &self.systemd.unit_exec_start {
            let align = match self.systemd.exec_start_matches {
                Some(true) => "matches running binary",
                Some(false) => "MISMATCH with running binary",
                None => "unknown",
            };
            let _ = writeln!(out, "- **Unit ExecStart:** `{exec}` ({align})");
        }
        let desktop_status = if self.systemd.desktop_installed {
            match (&self.systemd.desktop_exec, self.systemd.desktop_matches) {
                (Some(exec), Some(true)) => format!("installed (`{exec}`, matches running binary)"),
                (Some(exec), Some(false)) => {
                    format!("installed (`{exec}`, MISMATCH with running binary)")
                }
                _ => "installed".to_owned(),
            }
        } else {
            "not installed".to_owned()
        };
        let _ = writeln!(
            out,
            "- **Desktop entry:** {desktop_status}; icon: {}",
            if self.systemd.icon_installed {
                "installed"
            } else {
                "not installed"
            }
        );
        let linger = match self.systemd.linger {
            Some(true) => "yes",
            Some(false) => "no",
            None => "unknown",
        };
        let _ = writeln!(
            out,
            "- **Linger:** `{linger}` — {}",
            self.systemd.linger_note
        );
        if let Some(err) = &self.systemd.error {
            let _ = writeln!(out, "- **systemd error:** `{}`", single_line(err));
        }

        let _ = writeln!(out);
        let _ = writeln!(out, "### Config");
        let _ = writeln!(out, "- **Path:** `{}`", self.config.path);
        let config_state = if !self.config.exists {
            "not created yet (unconfigured)".to_owned()
        } else if self.config.valid {
            format!(
                "valid ({} destinations, {} plans)",
                self.config.destinations, self.config.plans
            )
        } else {
            let err = self
                .config
                .problem
                .as_ref()
                .map(Failure::one_line)
                .unwrap_or_else(|| "invalid".to_owned());
            format!("invalid: {err}")
        };
        let _ = writeln!(out, "- **Status:** {config_state}");

        let _ = writeln!(out);
        let _ = writeln!(out, "### Credential store");
        let status = match self.credentials.status {
            CredsStatus::Tpm2AndHost => "TPM2 + host key",
            CredsStatus::HostKeyOnly => "host-key only",
            CredsStatus::Unavailable => "unavailable",
        };
        let _ = writeln!(
            out,
            "- **{}:** {} — {}",
            self.credentials.backend, status, self.credentials.detail
        );
        if let Some(stderr) = &self.credentials.stderr {
            let _ = writeln!(out, "  ```text\n  {}\n  ```", stderr.trim());
        }

        let _ = writeln!(out);
        let _ = writeln!(out, "### External tools on PATH");
        for tool in &self.tools {
            let req = if tool.required {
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
                let _ = writeln!(out, "- `{}` ({req}): `{path}`{ver}", tool.name);
            } else {
                let note = tool
                    .note
                    .as_deref()
                    .map(|n| format!(" — {n}"))
                    .unwrap_or_default();
                let _ = writeln!(out, "- `{}` ({req}): missing{note}", tool.name);
            }
        }
        out
    }
}

/// Formats an uptime duration in seconds into a compact readable string.
pub fn format_uptime(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let mins = (secs % 3_600) / 60;
    let rem = secs % 60;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else if mins > 0 {
        format!("{mins}m {rem}s")
    } else {
        format!("{rem}s")
    }
}

fn single_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" / ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_uptime_compactly() {
        assert_eq!(format_uptime(42), "42s");
        assert_eq!(format_uptime(125), "2m 5s");
        assert_eq!(format_uptime(3665), "1h 1m");
        assert_eq!(format_uptime(90_000), "1d 1h");
    }

    #[test]
    fn markdown_includes_all_diagnostic_sections() {
        let view = DoctorView {
            checked_at: UnixTime::from_secs(1_700_000_000),
            binary_path: "/usr/local/bin/sietch".into(),
            version: "0.1.0".into(),
            daemon: DaemonHealth {
                reachable: true,
                socket: "/run/user/1000/sietch/sietch.sock".into(),
                uptime_secs: Some(3665),
                pid: Some(1234),
                problem: None,
            },
            systemd: SystemdHealth {
                available: true,
                service_state: "active".into(),
                socket_state: "listening".into(),
                unit_exec_start: Some("/usr/local/bin/sietch".into()),
                exec_start_matches: Some(true),
                desktop_installed: true,
                icon_installed: true,
                desktop_exec: Some("/usr/local/bin/sietch".into()),
                desktop_matches: Some(true),
                linger: Some(false),
                linger_note: "Backups run only while logged in.".into(),
                error: None,
            },
            config: ConfigHealth {
                path: "/home/u/.config/sietch/sietch.toml".into(),
                exists: true,
                valid: true,
                problem: None,
                destinations: 1,
                plans: 2,
            },
            credentials: CredsHealth {
                backend: "systemd-creds --user".into(),
                status: CredsStatus::Tpm2AndHost,
                detail: "Ready".into(),
                stderr: None,
            },
            tools: vec![ToolCheck {
                name: "systemd-creds".into(),
                required: false,
                found: true,
                path: Some("/usr/bin/systemd-creds".into()),
                version: Some("systemd 262".into()),
                note: None,
            }],
            markdown: String::new(),
        }
        .with_markdown();

        assert!(view.markdown.contains("## Sietch Diagnostics"));
        assert!(view.markdown.contains("uptime 1h 1m, pid 1234"));
        assert!(view.markdown.contains("`sietch.service` = `active`"));
        assert!(view.markdown.contains("**Linger:** `no`"));
        assert!(view.markdown.contains("TPM2 + host key"));
        assert!(view.markdown.contains("`/usr/bin/systemd-creds`"));
    }
}
