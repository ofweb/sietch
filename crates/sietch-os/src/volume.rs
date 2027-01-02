//! Identify the filesystem at an exact mount point, including when the
//! empty mount directory remains after unplugging a drive.
use std::io;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeState {
    Connected,
    Disconnected,
    WrongVolume,
}

#[cfg(target_os = "linux")]
fn source<'a>(table: &'a str, mount: &str) -> io::Result<Option<&'a str>> {
    let escaped = mount
        .replace('\\', "\\134")
        .replace(' ', "\\040")
        .replace('\t', "\\011")
        .replace('\n', "\\012");
    let mut found = None;
    for line in table.lines() {
        if line.split_ascii_whitespace().nth(4) != Some(escaped.as_str()) {
            continue;
        }
        if found.is_some() {
            return Err(io::Error::other(
                "multiple filesystems cover the mount point",
            ));
        }
        let (_, tail) = line
            .split_once(" - ")
            .ok_or_else(|| io::Error::other("invalid mount information"))?;
        found = Some(
            tail.split_ascii_whitespace()
                .nth(1)
                .ok_or_else(|| io::Error::other("missing mount source"))?,
        );
    }
    Ok(found)
}

#[cfg(target_os = "linux")]
pub fn volume_state(mount: &str, uuid: &str) -> io::Result<VolumeState> {
    use std::{fs, path::Path};
    if uuid.is_empty() || !uuid.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
        return Err(io::Error::other("invalid filesystem UUID"));
    }
    let table = fs::read_to_string("/proc/self/mountinfo")?;
    let Some(device) = source(&table, mount)? else {
        return Ok(VolumeState::Disconnected);
    };
    let expected = match fs::canonicalize(Path::new("/dev/disk/by-uuid").join(uuid)) {
        Ok(path) => path,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(VolumeState::WrongVolume),
        Err(err) => return Err(err),
    };
    if !device.starts_with("/dev/") || fs::canonicalize(device)? != expected {
        return Ok(VolumeState::WrongVolume);
    }
    Ok(VolumeState::Connected)
}

#[cfg(not(target_os = "linux"))]
pub fn volume_state(_mount: &str, _uuid: &str) -> io::Result<VolumeState> {
    Err(io::Error::other(
        "filesystem identity is unavailable on this platform",
    ))
}

/// Resolve a mounted filesystem's UUID for explicit enrollment.
#[cfg(target_os = "linux")]
pub fn volume_uuid(mount: &str) -> io::Result<String> {
    use std::fs;
    let mounts = fs::read_to_string("/proc/self/mountinfo")?;
    let device = source(&mounts, mount)?
        .filter(|s| s.starts_with("/dev/"))
        .ok_or_else(|| {
            io::Error::other("Choose the exact mount point of a connected local drive")
        })?;
    let device = fs::canonicalize(device)?;
    for item in fs::read_dir("/dev/disk/by-uuid")? {
        let item = item?;
        if fs::canonicalize(item.path()).is_ok_and(|p| p == device) {
            return item
                .file_name()
                .into_string()
                .map_err(|_| io::Error::other("Cannot read the filesystem UUID"));
        }
    }
    Err(io::Error::other(
        "No stable filesystem UUID for this volume",
    ))
}

#[cfg(not(target_os = "linux"))]
pub fn volume_uuid(_mount: &str) -> io::Result<String> {
    Err(io::Error::other("Drive enrollment requires Linux"))
}

/// Keep the verified mount open for the entire operation. After a lazy
/// unmount, paths relative to this descriptor still refer to that mount.
#[cfg(target_os = "linux")]
pub fn pin_volume(
    mount: &str,
    uuid: &str,
    path: &str,
) -> io::Result<(std::fs::File, std::path::PathBuf)> {
    use std::{fs, os::fd::AsRawFd, path::Path};
    let relative = Path::new(path)
        .strip_prefix(mount)
        .map_err(|_| io::Error::other("Destination lies outside the mount"))?;
    let handle = fs::File::open(mount)?;
    let fd = handle.as_raw_fd();
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{fd}"))?;
    let id = info
        .lines()
        .find_map(|s| s.strip_prefix("mnt_id:"))
        .map(str::trim)
        .ok_or_else(|| io::Error::other("Missing mount identity"))?;
    let table = fs::read_to_string("/proc/self/mountinfo")?;
    let line = table
        .lines()
        .find(|line| line.split_ascii_whitespace().next() == Some(id))
        .ok_or_else(|| io::Error::other("Drive was removed"))?;
    if source(line, mount)?.is_none() || volume_state(mount, uuid)? != VolumeState::Connected {
        return Err(io::Error::other(
            "Drive changed while opening the destination",
        ));
    }
    let mut pinned = std::path::PathBuf::from(format!("/proc/self/fd/{fd}"));
    for component in relative.components() {
        if !matches!(component, std::path::Component::Normal(_)) {
            return Err(io::Error::other("Invalid destination path"));
        }
        pinned.push(component);
        match fs::symlink_metadata(&pinned) {
            Ok(meta) if meta.is_symlink() => {
                return Err(io::Error::other(
                    "A removable destination cannot pass through a symbolic link",
                ));
            }
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok((handle, pinned))
}

#[cfg(not(target_os = "linux"))]
pub fn pin_volume(
    _mount: &str,
    _uuid: &str,
    _path: &str,
) -> io::Result<(std::fs::File, std::path::PathBuf)> {
    Err(io::Error::other("Drive enrollment requires Linux"))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    #[test]
    fn exact_mount_only() {
        let line = r"61 23 8:16 / /media/Camera\040drive rw - ext4 /dev/sdb rw";
        assert_eq!(
            source(line, "/media/Camera drive").unwrap(),
            Some("/dev/sdb")
        );
        assert_eq!(source(line, "/media/Camera").unwrap(), None);
        assert!(source(&format!("{line}\n{line}"), "/media/Camera drive").is_err());
        assert!(volume_state("/", "../bad").is_err());
    }
}
