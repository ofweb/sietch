//! AC power from Linux's power supply class.

use std::fs;
use std::path::Path;

fn read(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_owned())
}

/// Whether the computer is on AC power, from a `power_supply` folder:
///
/// - a mains supply (`type` = `Mains`) that's `online` means AC power;
/// - mains supplies that are all offline, or a discharging battery, mean
///   battery;
/// - nothing at all (a desktop, a VM) is AC power if there's no battery, and
///   unknown if nothing can be read.
pub fn ac_power_from(dir: &Path) -> Option<bool> {
    let entries = fs::read_dir(dir).ok()?;
    let mut mains = Vec::new();
    let mut batteries = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        match read(&path.join("type")).as_deref() {
            Some("Mains") => mains.push(read(&path.join("online")).as_deref() == Some("1")),
            // A wireless mouse's battery says nothing about the computer.
            Some("Battery") if read(&path.join("scope")).as_deref() != Some("Device") => {
                batteries.push(read(&path.join("status")));
            }
            _ => {}
        }
    }
    if !mains.is_empty() {
        return Some(mains.contains(&true));
    }
    if batteries.is_empty() {
        return Some(true);
    }
    if batteries
        .iter()
        .any(|s| s.as_deref() == Some("Discharging"))
    {
        return Some(false);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn supply(dir: &Path, name: &str, files: &[(&str, &str)]) {
        let path = dir.join(name);
        fs::create_dir_all(&path).unwrap();
        for (file, text) in files {
            fs::write(path.join(file), format!("{text}\n")).unwrap();
        }
    }

    #[test]
    fn reads_mains_and_batteries() {
        let laptop = tempfile::tempdir().unwrap();
        supply(laptop.path(), "AC", &[("type", "Mains"), ("online", "1")]);
        supply(
            laptop.path(),
            "BAT0",
            &[("type", "Battery"), ("status", "Charging")],
        );
        assert_eq!(ac_power_from(laptop.path()), Some(true));
        fs::write(laptop.path().join("AC/online"), "0\n").unwrap();
        assert_eq!(ac_power_from(laptop.path()), Some(false));

        let battery_only = tempfile::tempdir().unwrap();
        supply(
            battery_only.path(),
            "BAT0",
            &[("type", "Battery"), ("status", "Discharging")],
        );
        assert_eq!(ac_power_from(battery_only.path()), Some(false));
        fs::write(battery_only.path().join("BAT0/status"), "Full\n").unwrap();
        assert_eq!(ac_power_from(battery_only.path()), None);

        let desktop = tempfile::tempdir().unwrap();
        supply(
            desktop.path(),
            "hidpp_battery_0",
            &[
                ("type", "Battery"),
                ("scope", "Device"),
                ("status", "Discharging"),
            ],
        );
        supply(desktop.path(), "usb", &[("type", "USB")]);
        assert_eq!(ac_power_from(desktop.path()), Some(true));

        assert_eq!(ac_power_from(&desktop.path().join("missing")), None);
    }
}
