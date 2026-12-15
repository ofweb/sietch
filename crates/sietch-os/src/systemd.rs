//! Linux systemd user service, XDG desktop integration, credential store
//! probing, and external tool discovery.
//!
//! Pure helpers (unit/desktop parsing, path matching) compile on every
//! platform; live `systemctl`/`journalctl`/`loginctl`/`systemd-creds` probes
//! run on Linux and degrade cleanly elsewhere.

use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Domain state of a systemd user unit.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "active" => Self::Active,
            "listening" => Self::Listening,
            "inactive" => Self::Inactive,
            "failed" => Self::Failed,
            "not-installed" => Self::NotInstalled,
            "unavailable" => Self::Unavailable,
            other => Self::Other(other.to_owned()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Active => "active",
            Self::Listening => "listening",
            Self::Inactive => "inactive",
            Self::Failed => "failed",
            Self::NotInstalled => "not-installed",
            Self::Unavailable => "unavailable",
            Self::Other(s) => s.as_str(),
        }
    }
}

impl fmt::Display for UnitState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Result of running a short-lived system command (`systemctl`, `journalctl`,
/// etc.).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandReport {
    pub program: String,
    pub args: Vec<String>,
    pub code: Option<i32>,
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

impl CommandReport {
    /// Human-readable command line for printing what sietch ran.
    pub fn display_command(&self) -> String {
        if self.args.is_empty() {
            self.program.clone()
        } else {
            format!("{} {}", self.program, self.args.join(" "))
        }
    }
}

/// Snapshot of systemd user units, desktop entry alignment, and linger status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemdProbe {
    pub available: bool,
    pub service_installed: bool,
    pub socket_installed: bool,
    pub service_state: UnitState,
    pub socket_state: UnitState,
    pub unit_exec_start: Option<String>,
    pub exec_start_matches: Option<bool>,
    pub desktop_installed: bool,
    pub icon_installed: bool,
    pub desktop_exec: Option<String>,
    pub desktop_matches: Option<bool>,
    pub linger: Option<bool>,
    pub linger_note: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredsBackendStatus {
    Tpm2AndHost,
    HostKeyOnly,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredsProbe {
    pub backend: String,
    pub status: CredsBackendStatus,
    pub detail: String,
    pub stderr: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolProbe {
    pub name: String,
    pub required: bool,
    pub found: bool,
    pub path: Option<String>,
    pub version: Option<String>,
    pub note: Option<String>,
}

/// Whether this process has a graphical session capable of opening a browser.
pub fn has_graphical_session() -> bool {
    if cfg!(all(unix, not(target_os = "macos"))) {
        let non_empty = |var: &str| std::env::var_os(var).is_some_and(|v| !v.is_empty());
        non_empty("DISPLAY") || non_empty("WAYLAND_DISPLAY")
    } else {
        true
    }
}

pub fn xdg_config_home(home: &str) -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map_or_else(|| Path::new(home).join(".config"), PathBuf::from)
}

pub fn xdg_data_home(home: &str) -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map_or_else(|| Path::new(home).join(".local/share"), PathBuf::from)
}

pub fn systemd_user_dir(home: &str) -> PathBuf {
    xdg_config_home(home).join("systemd/user")
}

/// Where systemd looks for user units, earliest first (`systemd.unit(5)`,
/// "User Unit Search Path"), so the first one holding a unit is the one in
/// use. Units can come from elsewhere than `sietch daemon install`: NixOS
/// links them into `/etc/systemd/user`, distribution packages into
/// `/usr/lib/systemd/user`.
pub fn user_unit_dirs(home: &str) -> Vec<PathBuf> {
    let mut dirs = vec![systemd_user_dir(home)];
    dirs.extend(xdg_dirs("XDG_CONFIG_DIRS", "/etc/xdg").map(|d| d.join("systemd/user")));
    dirs.push(PathBuf::from("/etc/systemd/user"));
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(runtime).join("systemd/user"));
    }
    dirs.push(PathBuf::from("/run/systemd/user"));
    dirs.push(xdg_data_home(home).join("systemd/user"));
    dirs.extend(
        xdg_dirs("XDG_DATA_DIRS", "/usr/local/share:/usr/share").map(|d| d.join("systemd/user")),
    );
    dirs.push(PathBuf::from("/usr/local/lib/systemd/user"));
    dirs.push(PathBuf::from("/usr/lib/systemd/user"));
    dirs
}

/// The file systemd loads for the user unit `name`, wherever it was
/// installed.
pub fn find_user_unit(home: &str, name: &str) -> Option<PathBuf> {
    first_file(user_unit_dirs(home), name)
}

/// Where desktop environments look for `relative` (`applications/...`,
/// `icons/...`): the user's own data folder first, then `XDG_DATA_DIRS`,
/// which on NixOS holds the system and home-manager profiles.
fn find_data_file(home: &str, relative: &str) -> Option<PathBuf> {
    let dirs = std::iter::once(xdg_data_home(home))
        .chain(xdg_dirs("XDG_DATA_DIRS", "/usr/local/share:/usr/share"));
    first_file(dirs, relative)
}

fn first_file(dirs: impl IntoIterator<Item = PathBuf>, relative: &str) -> Option<PathBuf> {
    dirs.into_iter()
        .map(|dir| dir.join(relative))
        .find(|path| path.is_file())
}

fn xdg_dirs(var: &str, default: &str) -> impl Iterator<Item = PathBuf> {
    let value = std::env::var(var)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.to_owned());
    value
        .split(':')
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .collect::<Vec<_>>()
        .into_iter()
}

pub fn applications_dir(home: &str) -> PathBuf {
    xdg_data_home(home).join("applications")
}

pub fn icons_dir(home: &str) -> PathBuf {
    xdg_data_home(home).join("icons/hicolor/scalable/apps")
}

/// Formats an executable path for a systemd `ExecStart=` line, escaping `%`
/// specifiers as `%%` and quoting whitespace/quotes/backslashes.
pub fn format_systemd_exec(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('%', "%%");
    if raw
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '\\'))
    {
        let escaped = raw.replace('\\', "\\\\").replace('"', "\\\"");
        format!("\"{escaped}\"")
    } else {
        raw
    }
}

/// Formats an executable path for an XDG desktop entry `Exec=` line, escaping
/// `%` field codes as `%%` and quoting/escaping `"`, `` ` ``, `$`, `\` per the
/// Desktop Entry Specification.
pub fn format_desktop_exec(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('%', "%%");
    let needs_quote = raw.chars().any(|c| {
        c.is_whitespace()
            || matches!(
                c,
                '"' | '\''
                    | '\\'
                    | '$'
                    | '`'
                    | '>'
                    | '<'
                    | '~'
                    | '|'
                    | '&'
                    | ';'
                    | '*'
                    | '?'
                    | '#'
                    | '('
                    | ')'
            )
    });
    if needs_quote {
        let mut escaped = String::with_capacity(raw.len() + 2);
        escaped.push('"');
        for ch in raw.chars() {
            if matches!(ch, '"' | '`' | '$' | '\\') {
                escaped.push('\\');
            }
            escaped.push(ch);
        }
        escaped.push('"');
        escaped
    } else {
        raw
    }
}

pub fn render_service_unit(template: &str, exe: &Path) -> String {
    template.replace("/usr/bin/sietch", &format_systemd_exec(exe))
}

pub fn render_desktop_entry(template: &str, exe: &Path) -> String {
    template.replace("/usr/bin/sietch", &format_desktop_exec(exe))
}

/// Extracts the executable path from a systemd `ExecStart=` line.
pub fn parse_unit_exec_start(unit_text: &str) -> Option<String> {
    for line in unit_text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("ExecStart=") {
            // Systemd allows leading modifier prefixes like `-`, `@`, `+`, `!`.
            let rest = rest.trim_start_matches(['-', '@', '+', '!', ':']).trim();
            if let Some(exec) = first_shell_token(rest) {
                return Some(exec);
            }
        }
    }
    None
}

/// Extracts the executable path from a desktop entry `Exec=` line.
pub fn parse_desktop_exec(desktop_text: &str) -> Option<String> {
    for line in desktop_text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Exec=")
            && let Some(exec) = first_shell_token(rest.trim())
        {
            return Some(exec);
        }
    }
    None
}

fn first_shell_token(input: &str) -> Option<String> {
    let mut chars = input.chars().peekable();
    while chars.peek().is_some_and(|c| c.is_whitespace()) {
        chars.next();
    }
    let first = *chars.peek()?;
    if first == '"' || first == '\'' {
        let quote = chars.next()?;
        let mut out = String::new();
        while let Some(c) = chars.next() {
            if c == '\\' && quote == '"' {
                if let Some(escaped) = chars.next() {
                    out.push(escaped);
                }
            } else if c == quote {
                break;
            } else {
                out.push(c);
            }
        }
        (!out.is_empty()).then_some(out)
    } else {
        let token: String = chars.take_while(|c| !c.is_whitespace()).collect();
        (!token.is_empty()).then_some(token)
    }
}

/// Whether `configured` points to the same binary as `running` (canonicalizing
/// when both paths exist on disk).
pub fn paths_match(configured: &str, running: &Path) -> bool {
    let left = Path::new(configured);
    if left == running {
        return true;
    }
    match (std::fs::canonicalize(left), std::fs::canonicalize(running)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Runs `program` with `args`, capturing stdout and stderr.
pub fn run_command(program: &str, args: &[&str]) -> std::io::Result<CommandReport> {
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()?;
    Ok(CommandReport {
        program: program.to_owned(),
        args: args.iter().map(|s| (*s).to_owned()).collect(),
        code: output.status.code(),
        success: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// Reads the most recent lines from the user daemon's systemd journal.
pub fn daemon_journal_tail(lines: usize) -> std::io::Result<CommandReport> {
    let count = lines.to_string();
    run_command(
        "journalctl",
        &["--user", "-u", "sietch.service", "-n", &count, "--no-pager"],
    )
}

/// Finds an executable named `name` on the current process's `PATH`.
pub fn find_on_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Checks whether `name` is available on `PATH` and optionally captures its
/// version string.
pub fn probe_tool(
    name: &str,
    version_args: &[&str],
    required: bool,
    note: Option<&str>,
) -> ToolProbe {
    let Some(path) = find_on_path(name) else {
        return ToolProbe {
            name: name.to_owned(),
            required,
            found: false,
            path: None,
            version: None,
            note: note.map(ToOwned::to_owned),
        };
    };
    let version = if version_args.is_empty() {
        None
    } else {
        Command::new(&path)
            .args(version_args)
            .stdin(Stdio::null())
            .output()
            .ok()
            .filter(|out| out.status.success())
            .and_then(|out| {
                let text = String::from_utf8_lossy(&out.stdout);
                text.lines()
                    .find(|l| !l.trim().is_empty())
                    .map(|l| l.trim().chars().take(120).collect())
            })
    };
    ToolProbe {
        name: name.to_owned(),
        required,
        found: true,
        path: Some(path.to_string_lossy().into_owned()),
        version,
        note: note.map(ToOwned::to_owned),
    }
}

/// Probes Linux systemd user units, desktop entry, icon, and linger state.
pub fn probe_systemd(home: &str, running_exe: &Path) -> SystemdProbe {
    let service_path = find_user_unit(home, "sietch.service");
    let service_installed = service_path.is_some();
    let socket_installed = find_user_unit(home, "sietch.socket").is_some();
    let unit_exec_start = service_path
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| parse_unit_exec_start(&text));
    let exec_start_matches = unit_exec_start
        .as_deref()
        .map(|exec| paths_match(exec, running_exe));

    let desktop_path = find_data_file(home, "applications/sietch.desktop");
    let desktop_installed = desktop_path.is_some();
    let desktop_exec = desktop_path
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| parse_desktop_exec(&text));
    let desktop_matches = desktop_exec
        .as_deref()
        .map(|exec| paths_match(exec, running_exe));
    let icon_installed = find_data_file(home, "icons/hicolor/scalable/apps/sietch.svg").is_some();

    #[cfg(not(target_os = "linux"))]
    {
        return SystemdProbe {
            available: false,
            service_installed,
            socket_installed,
            service_state: UnitState::Unavailable,
            socket_state: UnitState::Unavailable,
            unit_exec_start,
            exec_start_matches,
            desktop_installed,
            icon_installed,
            desktop_exec,
            desktop_matches,
            linger: None,
            linger_note: "systemd user services apply to Linux.".to_owned(),
            error: None,
        };
    }

    #[cfg(target_os = "linux")]
    {
        let mut available = true;
        let mut error = None;

        let query_unit = |unit: &str, installed: bool| -> (UnitState, Option<String>) {
            match run_command("systemctl", &["--user", "is-active", unit]) {
                Ok(report) => {
                    let state = report.stdout.trim();
                    let err = report.stderr.trim().to_owned();
                    if state.is_empty() && !err.is_empty() {
                        (UnitState::Unavailable, Some(err))
                    } else if !installed && (state.is_empty() || state == "inactive") {
                        (UnitState::NotInstalled, None)
                    } else if state.is_empty() {
                        (UnitState::Other("unknown".to_owned()), None)
                    } else {
                        (UnitState::parse(state), None)
                    }
                }
                Err(io_err) => (UnitState::Unavailable, Some(io_err.to_string())),
            }
        };

        let (service_state, svc_err) = query_unit("sietch.service", service_installed);
        let (socket_state, sock_err) = query_unit("sietch.socket", socket_installed);
        if let Some(err) = svc_err.or(sock_err) {
            available = false;
            error = Some(err);
        }

        let linger = probe_linger();
        let linger_note = match linger {
            Some(true) => "Scheduled backups run even while you are logged out.".to_owned(),
            Some(false) => {
                "Backups run only while logged in. Run `loginctl enable-linger` to back up while logged out."
                    .to_owned()
            }
            None => "Could not determine linger status (`loginctl show-user`).".to_owned(),
        };

        SystemdProbe {
            available,
            service_installed,
            socket_installed,
            service_state,
            socket_state,
            unit_exec_start,
            exec_start_matches,
            desktop_installed,
            icon_installed,
            desktop_exec,
            desktop_matches,
            linger,
            linger_note,
            error,
        }
    }
}

#[cfg(target_os = "linux")]
fn probe_linger() -> Option<bool> {
    let user = std::env::var("USER")
        .ok()
        .filter(|u| !u.is_empty())
        .or_else(|| std::env::var("LOGNAME").ok().filter(|u| !u.is_empty()))
        .or_else(|| {
            run_command("id", &["-un"])
                .ok()
                .filter(|r| r.success)
                .map(|r| r.stdout.trim().to_owned())
                .filter(|u| !u.is_empty())
        })?;
    if let Ok(report) = run_command("loginctl", &["show-user", &user, "-p", "Linger", "--value"])
        && report.success
    {
        match report.stdout.trim() {
            "yes" => return Some(true),
            "no" => return Some(false),
            _ => {}
        }
    }
    // Fallback: systemd stores linger enablement as a marker file per user.
    let marker = Path::new("/var/lib/systemd/linger").join(&user);
    if Path::new("/var/lib/systemd/linger").is_dir() {
        return Some(marker.exists());
    }
    None
}

/// Probes whether Linux `systemd-creds --user` can encrypt and decrypt
/// credentials in memory, and whether TPM2 is available.
pub fn probe_systemd_creds() -> CredsProbe {
    let backend = "systemd-creds --user".to_owned();
    #[cfg(not(target_os = "linux"))]
    {
        return CredsProbe {
            backend,
            status: CredsBackendStatus::Unavailable,
            detail: "systemd-creds is only used on Linux.".to_owned(),
            stderr: None,
        };
    }

    #[cfg(target_os = "linux")]
    {
        const PROBE: &[u8] = b"sietch-doctor-probe";
        let encrypted = match pipe_command(
            "systemd-creds",
            &["encrypt", "--user", "--name=sietch-doctor-probe", "-", "-"],
            PROBE,
        ) {
            Ok((true, stdout, _)) if !stdout.is_empty() => stdout,
            Ok((_, _, stderr)) => {
                return CredsProbe {
                    backend,
                    status: CredsBackendStatus::Unavailable,
                    detail:
                        "Unavailable on this host; use env:// or file:// secret references instead."
                            .to_owned(),
                    stderr: non_empty_trimmed(&stderr),
                };
            }
            Err(err) => {
                return CredsProbe {
                    backend,
                    status: CredsBackendStatus::Unavailable,
                    detail:
                        "`systemd-creds` could not be executed; use env:// or file:// secret references instead."
                            .to_owned(),
                    stderr: Some(err.to_string()),
                };
            }
        };

        match pipe_command(
            "systemd-creds",
            &["decrypt", "--user", "--name=sietch-doctor-probe", "-", "-"],
            &encrypted,
        ) {
            Ok((true, stdout, _)) if stdout == PROBE => {
                if has_tpm2() {
                    CredsProbe {
                        backend,
                        status: CredsBackendStatus::Tpm2AndHost,
                        detail: "Ready (sealed with TPM2 + host key).".to_owned(),
                        stderr: None,
                    }
                } else {
                    CredsProbe {
                        backend,
                        status: CredsBackendStatus::HostKeyOnly,
                        detail: "Ready (host-key only; no TPM2 detected).".to_owned(),
                        stderr: None,
                    }
                }
            }
            Ok((_, _, stderr)) => CredsProbe {
                backend,
                status: CredsBackendStatus::Unavailable,
                detail: "Encrypted probe could not be decrypted; use env:// or file:// instead."
                    .to_owned(),
                stderr: non_empty_trimmed(&stderr),
            },
            Err(err) => CredsProbe {
                backend,
                status: CredsBackendStatus::Unavailable,
                detail: "`systemd-creds decrypt` failed; use env:// or file:// instead.".to_owned(),
                stderr: Some(err.to_string()),
            },
        }
    }
}

#[cfg(target_os = "linux")]
fn has_tpm2() -> bool {
    if let Ok(report) = run_command("systemd-analyze", &["has-tpm2", "--quiet"]) {
        if report.success {
            return true;
        }
        // Only fall back when `has-tpm2` isn't supported by an older
        // `systemd-analyze`; a normal exit code 1 means "no TPM2".
        if report.stderr.contains("Unknown command") {
            return run_command("systemd-creds", &["has-tpm2", "--quiet"]).is_ok_and(|r| r.success);
        }
        return false;
    }
    run_command("systemd-creds", &["has-tpm2", "--quiet"]).is_ok_and(|r| r.success)
}

#[cfg(target_os = "linux")]
fn pipe_command(
    program: &str,
    args: &[&str],
    input: &[u8],
) -> std::io::Result<(bool, Vec<u8>, String)> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input);
    }
    let output = child.wait_with_output()?;
    Ok((
        output.status.success(),
        output.stdout,
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

#[cfg(target_os = "linux")]
fn non_empty_trimmed(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.chars().take(600).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_units_are_looked_for_where_systemd_looks() {
        let dirs = user_unit_dirs("/home/alice");
        assert_eq!(dirs.first(), Some(&systemd_user_dir("/home/alice")));
        // NixOS's units, and a distribution package's.
        let position = |dir: &str| dirs.iter().position(|d| d == Path::new(dir));
        assert!(position("/etc/systemd/user").is_some());
        assert!(position("/etc/systemd/user") < position("/usr/lib/systemd/user"));
    }

    #[test]
    fn the_earliest_folder_holding_a_file_wins() {
        let temp = tempfile::tempdir().unwrap();
        let [user, system, missing] = ["user", "system", "missing"].map(|d| temp.path().join(d));
        std::fs::create_dir_all(&user).unwrap();
        std::fs::create_dir_all(&system).unwrap();
        std::fs::write(system.join("sietch.service"), "").unwrap();
        let dirs = || [missing.clone(), user.clone(), system.clone()];
        assert_eq!(
            first_file(dirs(), "sietch.service"),
            Some(system.join("sietch.service"))
        );
        std::fs::write(user.join("sietch.service"), "").unwrap();
        assert_eq!(
            first_file(dirs(), "sietch.service"),
            Some(user.join("sietch.service"))
        );
        assert_eq!(first_file(dirs(), "sietch.socket"), None);
    }

    #[test]
    fn parses_exec_start_plain_and_quoted() {
        let plain = "[Service]\nExecStart=/home/alice/.local/bin/sietch daemon run\n";
        assert_eq!(
            parse_unit_exec_start(plain).as_deref(),
            Some("/home/alice/.local/bin/sietch")
        );

        let quoted = "[Service]\nExecStart=\"/opt/my tools/sietch\" daemon run\n";
        assert_eq!(
            parse_unit_exec_start(quoted).as_deref(),
            Some("/opt/my tools/sietch")
        );
    }

    #[test]
    fn parses_desktop_exec_plain_and_quoted() {
        let plain = "[Desktop Entry]\nExec=/usr/local/bin/sietch ui --yes\n";
        assert_eq!(
            parse_desktop_exec(plain).as_deref(),
            Some("/usr/local/bin/sietch")
        );

        let quoted = "[Desktop Entry]\nExec=\"/home/a b/bin/sietch\" ui --yes\n";
        assert_eq!(
            parse_desktop_exec(quoted).as_deref(),
            Some("/home/a b/bin/sietch")
        );
    }

    #[test]
    fn formats_exec_paths_for_systemd_and_desktop_separately() {
        assert_eq!(
            format_systemd_exec(Path::new("/usr/local/bin/sietch")),
            "/usr/local/bin/sietch"
        );
        assert_eq!(
            format_systemd_exec(Path::new("/opt/100% tools/sietch")),
            "\"/opt/100%% tools/sietch\""
        );
        assert_eq!(
            format_desktop_exec(Path::new("/opt/$HOME/100% tools/sietch")),
            "\"/opt/\\$HOME/100%% tools/sietch\""
        );
    }
}
