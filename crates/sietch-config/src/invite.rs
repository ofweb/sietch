//! An invite: what a new computer needs to pair with the device that made
//! it ([ADR 0011](../../.workflow/decisions/adr/0011-devices-and-read-keys.md)).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sietch_types::{DestinationId, DeviceId};
use toml_edit::{DocumentMut, Table, value};

use crate::DestinationConfig;
use crate::edit::EditError;

/// The invite format's version.
pub const INVITE_VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invite {
    pub sietch_invite: u32,
    /// The id the new computer joins as.
    pub device: DeviceId,
    /// The device that made the invite.
    pub from: DeviceId,
    /// Its public signing key, hex: the new computer trusts the records it
    /// signs, and the devices those list.
    pub from_signing_key: String,
    /// Its public encryption key, hex: the new computer seals the read keys
    /// to its own repositories to it.
    pub from_encryption_key: String,
    /// A one-time secret, hex. The new computer proves with it that the keys
    /// it publishes are the invited device's.
    pub secret: String,
    /// The destinations to use, by the same names: the new computer gets a
    /// repository of its own in each, beside the others'. No passwords: it
    /// derives its own.
    #[serde(default)]
    pub destination: BTreeMap<DestinationId, DestinationConfig>,
}

impl Invite {
    /// The invite as a file, with a warning on top.
    pub fn to_text(&self) -> String {
        let body = toml::to_string(self).unwrap_or_default();
        format!(
            "# A sietch invite for `{}`, from `{}`. With this file, a computer can\n\
             # pair with `{}` as that device, once: keep it private, and delete it\n\
             # once `sietch join` has used it.\n\n{body}",
            self.device, self.from, self.from
        )
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let invite: Self = toml::from_str(text).map_err(|err| err.message().trim().to_owned())?;
        if invite.sietch_invite != INVITE_VERSION {
            return Err(format!(
                "it is a version {} invite, and this sietch reads version {INVITE_VERSION}",
                invite.sietch_invite
            ));
        }
        Ok(invite)
    }
}

/// `text` with `[device] id` set to `device` and the destinations added.
/// Destinations it already defines are kept as they are.
pub fn join_config(
    text: &str,
    device: &DeviceId,
    destinations: &BTreeMap<DestinationId, DestinationConfig>,
) -> Result<String, EditError> {
    let mut doc = text
        .parse::<DocumentMut>()
        .map_err(|err| EditError::Parse(err.message().trim().to_owned()))?;
    let device_table = doc
        .entry("device")
        .or_insert_with(|| toml_edit::Item::Table(Table::new()))
        .as_table_mut()
        .ok_or_else(|| EditError::Parse("`device` must be a table".to_owned()))?;
    device_table.insert("id", value(device.as_str()));
    let all = doc
        .entry("destination")
        .or_insert_with(|| {
            let mut table = Table::new();
            table.set_implicit(true);
            toml_edit::Item::Table(table)
        })
        .as_table_mut()
        .ok_or_else(|| EditError::Parse("`destination` must be a table".to_owned()))?;
    for (id, dest) in destinations {
        if all.contains_key(id.as_str()) {
            continue;
        }
        let mut table = Table::new();
        table.insert("plugin", value(dest.plugin.as_str()));
        for (key, setting) in &dest.settings {
            let setting = setting
                .to_string()
                .parse::<toml_edit::Value>()
                .map_err(|err| EditError::Parse(err.to_string()))?;
            table.insert(key, toml_edit::Item::Value(setting));
        }
        if let Some(volume) = &dest.volume {
            let mut fields = toml_edit::InlineTable::new();
            fields.insert("mount", volume.mount.as_str().into());
            fields.insert("uuid", volume.uuid.as_str().into());
            table.insert("volume", value(fields));
        }
        if let Some(password) = &dest.password {
            table.insert("password", value(password.as_str()));
        }
        table.decor_mut().set_prefix("\n");
        all.insert(id.as_str(), toml_edit::Item::Table(table));
    }
    Ok(doc.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;

    fn invite() -> Invite {
        let config = Config::from_toml(
            r#"
[destination.nas]
plugin   = "local"
path     = "/mnt/nas"
"#,
            "/home/u",
        )
        .unwrap()
        .config;
        Invite {
            sietch_invite: INVITE_VERSION,
            device: DeviceId::new("desk").unwrap(),
            from: DeviceId::new("laptop").unwrap(),
            from_signing_key: "ab".repeat(32),
            from_encryption_key: "ef".repeat(32),
            secret: "cd".repeat(32),
            destination: config.destination,
        }
    }

    #[test]
    fn an_invite_round_trips_and_warns() {
        let text = invite().to_text();
        assert!(text.starts_with("# A sietch invite for `desk`, from `laptop`."));
        assert_eq!(Invite::parse(&text).unwrap(), invite());
        assert!(!text.contains("password"));
        let newer = text.replace("sietch_invite = 2", "sietch_invite = 3");
        assert!(Invite::parse(&newer).unwrap_err().contains("version 3"));
    }

    #[test]
    fn joining_names_the_device_and_adds_the_destinations() {
        let invite = invite();
        let text = join_config("", &invite.device, &invite.destination).unwrap();
        let loaded = Config::from_toml(&text, "/home/u").unwrap();
        assert_eq!(loaded.config.device.id, Some(invite.device.clone()));
        assert_eq!(loaded.config.destination, invite.destination);

        // A config that has its own `nas` keeps it, and its comments.
        let own = "# mine\n[destination.nas]\nplugin = \"local\"\npath = \"/media/nas\"\npassword = \"env://X\"\n";
        let text = join_config(own, &invite.device, &invite.destination).unwrap();
        assert!(text.starts_with("# mine\n"));
        assert!(
            text.contains("/media/nas") && !text.contains("/mnt/nas"),
            "{text}"
        );
        assert!(text.contains("id = \"desk\""));
    }
}
