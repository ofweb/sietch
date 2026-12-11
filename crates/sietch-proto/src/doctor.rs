//! System health and redacted diagnostic reports (`sietch doctor` and the UI
//! Diagnostics panel).

use std::fmt::{self, Write as _};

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

/// Whether the daemon answered on its socket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DaemonHealth {
    Reachable {
        socket: String,
        uptime_secs: u64,
        pid: u32,
    },
    Unreachable {
        socket: String,
        problem: String,
    },
}

/// Domain state of a systemd user unit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "state", content = "detail", rename_all = "kebab-case")]
pub enum UnitState {
    Active,
    Listening,
    Inactive,
    Failed,
    NotInstalled,
    Unavailable,
    Other(String),
}

impl UnitState {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Active => "active",
            Self::Listening => "listening",
            Self::Inactive => "inactive",
            Self::Failed => "failed",
            Self::NotInstalled => "not-installed",
            Self::Unavailable => "unavailable",
            Self::Other(other) => other.as_str(),
        }
    }
}

impl fmt::Display for UnitState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SystemdHealth {
    /// Whether `systemctl --user` is available on this host.
    pub available: bool,
    pub service_state: UnitState,
    pub socket_state: UnitState,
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

/// State of this computer's configuration files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ConfigHealth {
    Unconfigured {
        path: String,
    },
    Valid {
        path: String,
        destinations: u32,
        plans: u32,
    },
    Invalid {
        path: String,
        problem: Failure,
    },
}

impl ConfigHealth {
    pub fn path(&self) -> &str {
        match self {
            Self::Unconfigured { path } | Self::Valid { path, .. } | Self::Invalid { path, .. } => {
                path
            }
        }
    }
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
    /// Builds a complete `DoctorView`, always computing its copyable Markdown
    /// report so no half-built state can escape.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        checked_at: UnixTime,
        binary_path: String,
        version: String,
        daemon: DaemonHealth,
        systemd: SystemdHealth,
        config: ConfigHealth,
        credentials: CredsHealth,
        tools: Vec<ToolCheck>,
    ) -> Self {
        let mut view = Self {
            checked_at,
            binary_path,
            version,
            daemon,
            systemd,
            config,
            credentials,
            tools,
            markdown: String::new(),
        };
        view.markdown = view.format_markdown();
        view
    }

    /// Formats a redacted, copyable Markdown summary suitable for bug reports.
    pub fn format_markdown(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "## Sietch Diagnostics");
        let _ = writeln!(out);
        let _ = writeln!(out, "- **Version:** `{}`", self.version);
        let _ = writeln!(out, "- **Binary:** `{}`", self.binary_path);
        match &self.daemon {
            DaemonHealth::Reachable {
                socket,
                uptime_secs,
                pid,
            } => {
                let _ = writeln!(
                    out,
                    "- **Daemon:** reachable (uptime {}, pid {pid}, socket `{socket}`)",
                    format_uptime(*uptime_secs)
                );
            }
            DaemonHealth::Unreachable { socket, problem } => {
                let _ = writeln!(out, "- **Daemon:** unreachable (`{socket}`: {problem})");
            }
        }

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
        let _ = writeln!(out, "- **Path:** `{}`", self.config.path());
        let config_state = match &self.config {
            ConfigHealth::Unconfigured { .. } => "not created yet (unconfigured)".to_owned(),
            ConfigHealth::Valid {
                destinations,
                plans,
                ..
            } => format!("valid ({destinations} destinations, {plans} plans)"),
            ConfigHealth::Invalid { problem, .. } => format!("invalid: {}", problem.one_line()),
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

/// Replaces occurrences of `home` (e.g. `/home/alice`) with `~` so usernames
/// inside paths and stderr lines are redacted before entering diagnostics.
pub fn redact_home(text: &str, home: &str) -> String {
    let home = home.trim_end_matches('/');
    if home.is_empty() || home == "/" {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(idx) = rest.find(home) {
        out.push_str(&rest[..idx]);
        let after = &rest[idx + home.len()..];
        let boundary = after.is_empty()
            || matches!(
                after.as_bytes()[0],
                b'/' | b' '
                    | b'\t'
                    | b'\n'
                    | b'\r'
                    | b':'
                    | b'"'
                    | b'\''
                    | b'`'
                    | b')'
                    | b','
                    | b';'
            );
        if boundary {
            out.push('~');
        } else {
            out.push_str(home);
        }
        rest = after;
    }
    out.push_str(rest);
    out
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
    fn redacts_home_paths_without_clobbering_similar_prefixes() {
        assert_eq!(
            redact_home("opening `/home/alice/.config/sietch` failed", "/home/alice"),
            "opening `~/.config/sietch` failed"
        );
        assert_eq!(
            redact_home("/home/alice2/file", "/home/alice"),
            "/home/alice2/file"
        );
        assert_eq!(redact_home("/home/alice", "/home/alice"), "~");
    }

    #[test]
    fn markdown_includes_all_diagnostic_sections() {
        let view = DoctorView::new(
            UnixTime::from_secs(1_700_000_000),
            "/usr/local/bin/sietch".into(),
            "0.1.0".into(),
            DaemonHealth::Reachable {
                socket: "/run/user/1000/sietch/sietch.sock".into(),
                uptime_secs: 3665,
                pid: 1234,
            },
            SystemdHealth {
                available: true,
                service_state: UnitState::Active,
                socket_state: UnitState::Listening,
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
            ConfigHealth::Valid {
                path: "~/.config/sietch/sietch.toml".into(),
                destinations: 1,
                plans: 2,
            },
            CredsHealth {
                backend: "systemd-creds --user".into(),
                status: CredsStatus::Tpm2AndHost,
                detail: "Ready".into(),
                stderr: None,
            },
            vec![ToolCheck {
                name: "systemd-creds".into(),
                required: false,
                found: true,
                path: Some("/usr/bin/systemd-creds".into()),
                version: Some("systemd 262".into()),
                note: None,
            }],
        );

        assert!(view.markdown.contains("## Sietch Diagnostics"));
        assert!(view.markdown.contains("uptime 1h 1m, pid 1234"));
        assert!(view.markdown.contains("`sietch.service` = `active`"));
        assert!(view.markdown.contains("**Linger:** `no`"));
        assert!(view.markdown.contains("TPM2 + host key"));
        assert!(view.markdown.contains("`/usr/bin/systemd-creds`"));
    }
}
