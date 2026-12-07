//! Who may write records in a setup, and which settings edits hold
//! ([ADR 0011](../../docs/adr/0011-joining-members-and-settings.md)).
//!
//! The administrator's member list says which devices belong and which key
//! each signs with; nothing else does, so another device's word can't add
//! one. Before a setup has an administrator, a device's key is trusted the
//! first time it is seen, as in M4.

use std::collections::BTreeMap;

use sietch_types::{DeviceId, Role, UnixTime};

use crate::PublicKey;

/// One device in the administrator's member list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub device: DeviceId,
    pub key: PublicKey,
    pub role: Role,
    pub added_at: UnixTime,
    pub removed: Option<Removed>,
}

/// When a device was removed, and its last record that still counts: the
/// last one the administrator had read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Removed {
    pub at: UnixTime,
    pub after: u64,
}

/// What this device knows of the setup it's in.
#[derive(Debug, Clone, Copy)]
pub struct Setup<'a> {
    pub this: &'a DeviceId,
    pub own_key: PublicKey,
    pub administrator: Option<(&'a DeviceId, PublicKey)>,
    /// The administrator's member list.
    pub members: &'a [Member],
}

/// Which of a device's records to read, and how to check them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::large_enum_variant,
    reason = "made and used at once, one device at a time"
)]
pub enum Trust {
    /// Signed with `key`; records after `until` don't count.
    Key { key: PublicKey, until: Option<u64> },
    /// No administrator yet: the key the device publishes, the first time
    /// it's seen.
    FirstSight,
    /// The device isn't in the member list: none of its records count.
    NotMember,
}

impl Setup<'_> {
    pub fn trust(&self, device: &DeviceId) -> Trust {
        if device == self.this {
            return Trust::Key {
                key: self.own_key,
                until: None,
            };
        }
        let Some((administrator, key)) = self.administrator else {
            return Trust::FirstSight;
        };
        if device == administrator {
            return Trust::Key { key, until: None };
        }
        self.members
            .iter()
            .find(|member| &member.device == device)
            .map_or(Trust::NotMember, |member| Trust::Key {
                key: member.key,
                until: member.removed.map(|removed| removed.after),
            })
    }

    pub fn is_administrator(&self) -> bool {
        self.administrator
            .is_some_and(|(administrator, _)| administrator == self.this)
    }
}

/// An edit of one of a device's config files: `text` is `None` when the
/// file was removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigEdit {
    pub editor: DeviceId,
    pub path: String,
    pub edited_at: UnixTime,
    pub text: Option<String>,
}

/// The edits of `scope`'s config files that hold, by path: of the edits by
/// the device itself or the administrator, the newest. Equal times go to
/// the greater editor, so every device picks the same edit.
pub fn effective_config(
    scope: &DeviceId,
    administrator: Option<&DeviceId>,
    edits: impl IntoIterator<Item = ConfigEdit>,
) -> BTreeMap<String, ConfigEdit> {
    let mut holding = BTreeMap::<String, ConfigEdit>::new();
    for edit in edits {
        if &edit.editor != scope && Some(&edit.editor) != administrator {
            continue;
        }
        match holding.get(&edit.path) {
            Some(held) if (held.edited_at, &held.editor) >= (edit.edited_at, &edit.editor) => {}
            _ => {
                holding.insert(edit.path.clone(), edit);
            }
        }
    }
    holding
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DeviceKey;

    fn device(id: &str) -> DeviceId {
        id.parse().unwrap()
    }

    fn key(seed: u8) -> PublicKey {
        DeviceKey::from_seed([seed; 32]).public()
    }

    fn member(id: &str, seed: u8, removed_after: Option<u64>) -> Member {
        Member {
            device: device(id),
            key: key(seed),
            role: Role::Member,
            added_at: UnixTime::from_secs(1),
            removed: removed_after.map(|after| Removed {
                at: UnixTime::from_secs(2),
                after,
            }),
        }
    }

    #[test]
    fn without_an_administrator_keys_are_trusted_on_first_sight() {
        let desk = device("desk");
        let setup = Setup {
            this: &desk,
            own_key: key(1),
            administrator: None,
            members: &[],
        };
        assert_eq!(
            setup.trust(&desk),
            Trust::Key {
                key: key(1),
                until: None
            }
        );
        assert_eq!(setup.trust(&device("laptop")), Trust::FirstSight);
        assert!(!setup.is_administrator());
    }

    #[test]
    fn with_an_administrator_only_its_members_count() {
        let (desk, laptop) = (device("desk"), device("laptop"));
        let members = [member("nas", 3, None), member("old", 4, Some(7))];
        let setup = Setup {
            this: &desk,
            own_key: key(1),
            administrator: Some((&laptop, key(2))),
            members: &members,
        };
        assert_eq!(
            setup.trust(&laptop),
            Trust::Key {
                key: key(2),
                until: None
            }
        );
        assert_eq!(
            setup.trust(&device("nas")),
            Trust::Key {
                key: key(3),
                until: None
            }
        );
        assert_eq!(
            setup.trust(&device("old")),
            Trust::Key {
                key: key(4),
                until: Some(7)
            }
        );
        assert_eq!(setup.trust(&device("intruder")), Trust::NotMember);
        assert!(!setup.is_administrator());
        let setup = Setup {
            this: &laptop,
            ..setup
        };
        assert!(setup.is_administrator());
    }

    fn edit(editor: &str, path: &str, at: i64, text: Option<&str>) -> ConfigEdit {
        ConfigEdit {
            editor: device(editor),
            path: path.to_owned(),
            edited_at: UnixTime::from_secs(at),
            text: text.map(str::to_owned),
        }
    }

    #[test]
    fn the_newest_edit_by_the_device_or_the_administrator_holds() {
        let (desk, laptop) = (device("desk"), device("laptop"));
        let edits = vec![
            edit("desk", "sietch.toml", 10, Some("a")),
            edit("laptop", "sietch.toml", 20, Some("b")),
            edit("intruder", "sietch.toml", 30, Some("c")),
            edit("desk", "conf.d/x.toml", 5, Some("x")),
            edit("laptop", "conf.d/x.toml", 6, None),
            edit("desk", "conf.d/y.toml", 7, Some("y")),
        ];
        let holding = effective_config(&desk, Some(&laptop), edits.clone());
        assert_eq!(holding["sietch.toml"].text.as_deref(), Some("b"));
        assert_eq!(holding["conf.d/x.toml"].text, None);
        assert_eq!(holding["conf.d/y.toml"].text.as_deref(), Some("y"));
        // In any order, the same result.
        let reversed = effective_config(&desk, Some(&laptop), edits.into_iter().rev());
        assert_eq!(holding, reversed);
        // Without an administrator, only the device's own edits count.
        let alone = effective_config(
            &desk,
            None,
            vec![
                edit("desk", "sietch.toml", 10, Some("a")),
                edit("laptop", "sietch.toml", 20, Some("b")),
            ],
        );
        assert_eq!(alone["sietch.toml"].text.as_deref(), Some("a"));
    }

    #[test]
    fn equal_times_go_to_the_greater_editor() {
        let desk = device("desk");
        let laptop = device("laptop");
        let edits = [
            edit("desk", "sietch.toml", 10, Some("desk's")),
            edit("laptop", "sietch.toml", 10, Some("laptop's")),
        ];
        for order in [edits.to_vec(), edits.iter().rev().cloned().collect()] {
            let holding = effective_config(&desk, Some(&laptop), order);
            assert_eq!(holding["sietch.toml"].text.as_deref(), Some("laptop's"));
        }
    }
}
