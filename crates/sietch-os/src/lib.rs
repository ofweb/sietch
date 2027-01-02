//! Everything that differs per platform. Linux first (ADR 0007): elsewhere
//! the device's state is unknown and the service hooks do nothing, so the
//! rest of sietch builds and runs unchanged.

mod volume;
pub use volume::{VolumeState, pin_volume, volume_state, volume_uuid};
mod power;
mod systemd;

use std::time::Duration;

use sietch_sched::Conditions;

pub use power::ac_power_from;
pub use systemd::{
    CommandReport, CredsBackendStatus, CredsProbe, SystemdProbe, ToolProbe, UnitState,
    applications_dir, daemon_journal_tail, find_on_path, find_user_unit, format_desktop_exec,
    format_systemd_exec, has_graphical_session, icons_dir, parse_desktop_exec,
    parse_unit_exec_start, paths_match, probe_systemd, probe_systemd_creds, probe_tool,
    render_desktop_entry, render_service_unit, run_command, systemd_user_dir, xdg_config_home,
    xdg_data_home,
};

/// The computer's name, as the system has it.
pub fn hostname() -> String {
    gethostname::gethostname().to_string_lossy().into_owned()
}

/// Opens `url` in the person's browser, without waiting for it.
pub fn open_in_browser(url: &str) -> std::io::Result<()> {
    let mut command = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else if cfg!(windows) {
        let mut command = std::process::Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else {
        std::process::Command::new("xdg-open")
    };
    command
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(drop)
}

/// Whether the computer is on AC power, from `/sys/class/power_supply`.
/// `None` when it can't tell.
pub fn ac_power() -> Option<bool> {
    if cfg!(target_os = "linux") {
        ac_power_from(std::path::Path::new("/sys/class/power_supply"))
    } else {
        None
    }
}

/// Whether the network is metered, from NetworkManager. `None` without
/// NetworkManager, or off Linux.
pub async fn metered() -> Option<bool> {
    #[cfg(target_os = "linux")]
    {
        linux::metered().await
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// The device's state, as far as it can be read.
pub async fn conditions() -> Conditions {
    Conditions {
        ac_power: ac_power(),
        metered: metered().await,
    }
}

/// The listening socket systemd passed in, with socket activation.
#[cfg(unix)]
pub fn activation_socket() -> std::io::Result<Option<std::os::unix::net::UnixListener>> {
    #[cfg(target_os = "linux")]
    {
        listenfd::ListenFd::from_env().take_unix_listener(0)
    }
    #[cfg(not(target_os = "linux"))]
    {
        Ok(None)
    }
}

/// Where notifications go instead of the desktop, for tests: each is
/// appended to this file as a line, title and body split by a tab.
pub const NOTIFY_LOG_ENV: &str = "SIETCH_NOTIFY_LOG";

/// Shows a desktop notification, through the freedesktop notification
/// service on Linux. Does nothing where there's none; blocks until it's
/// shown, so call it off the daemon's core.
pub fn notify(title: &str, body: &str) {
    if let Some(log) = std::env::var_os(NOTIFY_LOG_ENV) {
        use std::io::Write;
        let line = |text: &str| text.replace(['\t', '\n'], " ");
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
        {
            let _ = writeln!(file, "{}\t{}", line(title), line(body));
        }
        return;
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            runtime.block_on(linux::notify(title, body));
        }
    }
}

/// Tells systemd the service is ready (`Type=notify`). Does nothing outside
/// systemd.
pub fn notify_ready() {
    #[cfg(target_os = "linux")]
    {
        let _ = sd_notify::notify(&[sd_notify::NotifyState::Ready]);
    }
}

/// Tells systemd the service is stopping.
pub fn notify_stopping() {
    #[cfg(target_os = "linux")]
    {
        let _ = sd_notify::notify(&[sd_notify::NotifyState::Stopping]);
    }
}

/// How often systemd's watchdog wants to hear from the service, if it's on.
pub fn watchdog_interval() -> Option<Duration> {
    #[cfg(target_os = "linux")]
    {
        sd_notify::watchdog_enabled()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Tells systemd's watchdog the service is alive.
pub fn notify_watchdog() {
    #[cfg(target_os = "linux")]
    {
        let _ = sd_notify::notify(&[sd_notify::NotifyState::Watchdog]);
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::HashMap;
    use std::time::Duration;

    use zbus::OwnedVariant;
    use zbus::Variant;

    /// A notification through the session bus, as `notify-send` sends it.
    pub async fn notify(title: &str, body: &str) {
        let send = async {
            let bus = zbus::Connection::session().await.ok()?;
            let hints: HashMap<&str, Variant<'_>> = HashMap::new();
            bus.call_method(
                Some("org.freedesktop.Notifications"),
                "/org/freedesktop/Notifications",
                Some("org.freedesktop.Notifications"),
                "Notify",
                &(
                    "sietch",
                    0u32,
                    "",
                    title,
                    body,
                    Vec::<&str>::new(),
                    hints,
                    -1i32,
                ),
            )
            .await
            .ok()
        };
        // Nobody showing notifications must not stall the daemon.
        let _ = tokio::time::timeout(Duration::from_secs(5), send).await;
    }

    /// NetworkManager's `NMMetered`: 1 yes, 2 no, 3 guessed yes, 4 guessed
    /// no, 0 unknown.
    pub async fn metered() -> Option<bool> {
        let ask = async {
            let bus = zbus::Connection::system().await.ok()?;
            let reply = bus
                .call_method(
                    Some("org.freedesktop.NetworkManager"),
                    "/org/freedesktop/NetworkManager",
                    Some("org.freedesktop.DBus.Properties"),
                    "Get",
                    &("org.freedesktop.NetworkManager", "Metered"),
                )
                .await
                .ok()?;
            let value: OwnedVariant = reply.body().deserialize().ok()?;
            u32::try_from(value).ok()
        };
        // A wedged bus must not stall the daemon.
        let state = tokio::time::timeout(Duration::from_secs(5), ask)
            .await
            .ok()
            .flatten()?;
        match state {
            1 | 3 => Some(true),
            2 | 4 => Some(false),
            _ => None,
        }
    }
}

/// Catch replacement and in-place edits while a file is being compared.
pub fn unchanged(before: &std::fs::Metadata, after: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (
            before.dev(),
            before.ino(),
            before.ctime(),
            before.ctime_nsec(),
        ) != (after.dev(), after.ino(), after.ctime(), after.ctime_nsec())
        {
            return false;
        }
    }
    before.is_file()
        && after.is_file()
        && before.len() == after.len()
        && before
            .modified()
            .is_ok_and(|t| after.modified().is_ok_and(|other| t == other))
}

/// Only reuse an explicit content comparison for the same filesystem object
/// and change time. Platforms without a change indicator verify on demand.
pub fn file_stamp(meta: &std::fs::Metadata) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.is_file().then(|| {
            format!(
                "{}:{}:{}:{}:{}:{}:{}",
                meta.dev(),
                meta.ino(),
                meta.len(),
                meta.mtime(),
                meta.mtime_nsec(),
                meta.ctime(),
                meta.ctime_nsec()
            )
        })
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}
