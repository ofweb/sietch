//! An invite: what a new computer needs to join a setup.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sietch_types::{DestinationId, DeviceId};
use toml_edit::{DocumentMut, Table, value};

use crate::DestinationConfig;
use crate::edit::EditError;

/// The invite format's version.
pub const INVITE_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invite {
    pub sietch_invite: u32,
    /// The id the new computer joins as.
    pub device: DeviceId,
    pub administrator: DeviceId,
    /// The administrator's public key, hex: the new computer trusts the
    /// member list it signs.
    pub administrator_key: String,
    /// A one-time secret, hex. The new computer proves with it that the key
    /// it publishes is the invited device's.
    pub secret: String,
    /// The destinations to join: the same repositories, the same names.
    #[serde(default)]
    pub destination: BTreeMap<DestinationId, DestinationConfig>,
}

impl Invite {
    /// The invite as a file, with a warning on top.
    pub fn to_text(&self) -> String {
        let body = toml::to_string(self).unwrap_or_default();
        format!(
            "# A sietch invite for `{}`, from `{}`. With this file and the\n\
             # destinations' passwords, a computer can join the setup as that device:\n\
             # keep it private, and delete it once `sietch join` has used it.\n\n{body}",
            self.device, self.administrator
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
        table.insert("password", value(dest.password.as_str()));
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
password = "env://NAS"
"#,
            "/home/u",
        )
        .unwrap()
        .config;
        Invite {
            sietch_invite: INVITE_VERSION,
            device: DeviceId::new("desk").unwrap(),
            administrator: DeviceId::new("laptop").unwrap(),
            administrator_key: "ab".repeat(32),
            secret: "cd".repeat(32),
            destination: config.destination,
        }
    }

    #[test]
    fn an_invite_round_trips_and_warns() {
        let text = invite().to_text();
        assert!(text.starts_with("# A sietch invite for `desk`, from `laptop`."));
        assert_eq!(Invite::parse(&text).unwrap(), invite());
        let newer = text.replace("sietch_invite = 1", "sietch_invite = 2");
        assert!(Invite::parse(&newer).unwrap_err().contains("version 2"));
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
