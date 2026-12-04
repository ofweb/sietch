//! Pure domain identifiers and newtypes shared across sietch crates.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Error returned when a domain identifier or value fails validation.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TypeError {
    #[error("{kind} must not be empty")]
    Empty { kind: &'static str },

    #[error("invalid {kind} `{value}`: {reason}")]
    Invalid {
        kind: &'static str,
        value: String,
        reason: &'static str,
    },
}

fn validate_slug(kind: &'static str, value: &str) -> Result<(), TypeError> {
    if value.is_empty() {
        return Err(TypeError::Empty { kind });
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(TypeError::Invalid {
            kind,
            value: value.to_owned(),
            reason: "must contain only ASCII letters, digits, `-`, `_`, or `.`",
        });
    }
    Ok(())
}

macro_rules! slug_id {
    ($(#[$meta:meta])* $name:ident, $kind:literal) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Result<Self, TypeError> {
                let value = value.into();
                validate_slug($kind, &value)?;
                Ok(Self(value))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl FromStr for $name {
            type Err = TypeError;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Self::new(s)
            }
        }

        impl TryFrom<String> for $name {
            type Error = TypeError;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::new(value)
            }
        }

        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.0
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }
    };
}

slug_id!(
    /// Identifier of a machine running sietch.
    HostId,
    "host id"
);
slug_id!(
    /// Identifier of a configured storage destination.
    DestinationId,
    "destination id"
);
slug_id!(
    /// Identifier of a recurring backup plan.
    PlanId,
    "plan id"
);
slug_id!(
    /// Identifier of an item namespace.
    NamespaceId,
    "namespace id"
);
slug_id!(
    /// Identifier of a queued or historical job.
    JobId,
    "job id"
);
slug_id!(
    /// Identifier of a restic snapshot.
    SnapshotId,
    "snapshot id"
);

/// Human-readable name of a rule.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RuleName(String);

impl RuleName {
    pub fn new(value: impl Into<String>) -> Result<Self, TypeError> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(TypeError::Empty { kind: "rule name" });
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RuleName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for RuleName {
    type Err = TypeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new(s)
    }
}

impl TryFrom<String> for RuleName {
    type Error = TypeError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<RuleName> for String {
    fn from(value: RuleName) -> Self {
        value.0
    }
}

/// Registered item identifier in `namespace/name` form.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ItemId {
    namespace: NamespaceId,
    name: String,
}

impl ItemId {
    pub fn new(namespace: NamespaceId, name: impl Into<String>) -> Result<Self, TypeError> {
        let name = name.into();
        validate_slug("item name", &name)?;
        Ok(Self { namespace, name })
    }

    pub fn namespace(&self) -> &NamespaceId {
        &self.namespace
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

impl fmt::Display for ItemId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.namespace, self.name)
    }
}

impl FromStr for ItemId {
    type Err = TypeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let Some((ns, name)) = s.split_once('/') else {
            return Err(TypeError::Invalid {
                kind: "item id",
                value: s.to_owned(),
                reason: "must be in `namespace/item` form",
            });
        };
        if name.contains('/') {
            return Err(TypeError::Invalid {
                kind: "item id",
                value: s.to_owned(),
                reason: "namespaces are one level deep (`namespace/item`)",
            });
        }
        Self::new(NamespaceId::new(ns)?, name)
    }
}

impl TryFrom<String> for ItemId {
    type Error = TypeError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl From<ItemId> for String {
    fn from(value: ItemId) -> Self {
        value.to_string()
    }
}

/// Reference to a secret stored outside config (e.g. `op://sietch/restic/password`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SecretRef(String);

impl SecretRef {
    pub fn new(value: impl Into<String>) -> Result<Self, TypeError> {
        let value = value.into();
        let Some((scheme, rest)) = value.split_once("://") else {
            return Err(TypeError::Invalid {
                kind: "secret reference",
                value,
                reason: "must include a `scheme://` prefix",
            });
        };
        if scheme.is_empty()
            || !scheme
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'+'))
        {
            return Err(TypeError::Invalid {
                kind: "secret reference",
                value,
                reason: "scheme must be lowercase ASCII",
            });
        }
        if rest.is_empty() {
            return Err(TypeError::Invalid {
                kind: "secret reference",
                value,
                reason: "target after `://` must not be empty",
            });
        }
        Ok(Self(value))
    }

    pub fn scheme(&self) -> &str {
        self.0
            .split_once("://")
            .map(|(scheme, _)| scheme)
            .unwrap_or_default()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SecretRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for SecretRef {
    type Err = TypeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new(s)
    }
}

impl TryFrom<String> for SecretRef {
    type Error = TypeError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<SecretRef> for String {
    fn from(value: SecretRef) -> Self {
        value.0
    }
}

/// Repository URL passed to restic (e.g. `rclone:drive:sietch/laptop`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RepoUrl(String);

impl RepoUrl {
    pub fn new(value: impl Into<String>) -> Result<Self, TypeError> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(TypeError::Empty { kind: "repo url" });
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RepoUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for RepoUrl {
    type Err = TypeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new(s)
    }
}

impl TryFrom<String> for RepoUrl {
    type Error = TypeError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<RepoUrl> for String {
    fn from(value: RepoUrl) -> Self {
        value.0
    }
}

/// Non-negative size in bytes.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct ByteSize(u64);

impl ByteSize {
    pub const ZERO: Self = Self(0);

    pub const fn from_bytes(bytes: u64) -> Self {
        Self(bytes)
    }

    pub const fn as_bytes(self) -> u64 {
        self.0
    }
}

impl fmt::Display for ByteSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} B", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_ids_validate_characters() {
        assert_eq!(
            PlanId::new("drive-hourly").unwrap().as_str(),
            "drive-hourly"
        );
        assert!(PlanId::new("").is_err());
        assert!(PlanId::new("has space").is_err());
        assert!(PlanId::new("a/b").is_err());
    }

    #[test]
    fn item_id_requires_single_namespace() {
        let item: ItemId = "minecraft/adventure".parse().unwrap();
        assert_eq!(item.namespace().as_str(), "minecraft");
        assert_eq!(item.name(), "adventure");
        assert_eq!(item.to_string(), "minecraft/adventure");

        assert!("adventure".parse::<ItemId>().is_err());
        assert!("a/b/c".parse::<ItemId>().is_err());
    }

    #[test]
    fn secret_ref_parses_scheme() {
        let secret: SecretRef = "op://sietch/restic-laptop-b2/password".parse().unwrap();
        assert_eq!(secret.scheme(), "op");
        assert!("plain-password".parse::<SecretRef>().is_err());
        assert!("op://".parse::<SecretRef>().is_err());
        assert!("OP://vault/item".parse::<SecretRef>().is_err());
    }

    #[test]
    fn byte_size_orders_and_formats() {
        assert!(ByteSize::from_bytes(10) < ByteSize::from_bytes(20));
        assert_eq!(ByteSize::from_bytes(512).to_string(), "512 B");
    }
}
