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
    /// Identifier of a device: a computer running sietch.
    DeviceId,
    "device id"
);
impl DeviceId {
    /// A device id from a hostname: its first label, with anything a slug
    /// can't hold turned into `-`. `laptop.local` is `laptop`.
    pub fn from_hostname(hostname: &str) -> Self {
        let name: String = hostname
            .split('.')
            .next()
            .unwrap_or_default()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        if name.is_empty() {
            Self("device".to_owned())
        } else {
            Self(name)
        }
    }
}

slug_id!(
    /// Identifier of a configured storage destination.
    DestinationId,
    "destination id"
);
slug_id!(
    /// Identifier of a plugin, e.g. the `local` storage plugin.
    PluginId,
    "plugin id"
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
    /// Identifier of a restic snapshot.
    SnapshotId,
    "snapshot id"
);

/// Identifier of a queued or finished job on this device, counting up from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JobId(u64);

impl JobId {
    pub const fn new(id: u64) -> Self {
        Self(id)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for JobId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for JobId {
    type Err = TypeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        s.trim().parse().map(Self).map_err(|_| TypeError::Invalid {
            kind: "job id",
            value: s.to_owned(),
            reason: "expected a job number",
        })
    }
}

/// Which jobs run first: urgent before normal before background.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum JobPriority {
    Urgent,
    #[default]
    Normal,
    Background,
}

impl JobPriority {
    pub const ALL: [Self; 3] = [Self::Urgent, Self::Normal, Self::Background];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Urgent => "urgent",
            Self::Normal => "normal",
            Self::Background => "background",
        }
    }
}

impl fmt::Display for JobPriority {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for JobPriority {
    type Err = TypeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|p| p.as_str() == s)
            .ok_or_else(|| TypeError::Invalid {
                kind: "priority",
                value: s.to_owned(),
                reason: "expected urgent, normal or background",
            })
    }
}

/// A device's part in a setup: the administrator invites and removes
/// devices, edits anyone's settings, and runs cleanup and check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Administrator,
    Member,
}

impl Role {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Administrator => "administrator",
            Self::Member => "member",
        }
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Role {
    type Err = TypeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        [Self::Administrator, Self::Member]
            .into_iter()
            .find(|r| r.as_str() == s)
            .ok_or_else(|| TypeError::Invalid {
                kind: "role",
                value: s.to_owned(),
                reason: "expected administrator or member",
            })
    }
}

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

impl ByteSize {
    /// Formats with binary units (`1.5 GiB`), for people rather than machines.
    pub fn human(self) -> String {
        const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
        let mut unit = 0;
        let mut value = self.0;
        let mut rem = 0;
        while value >= 1024 && unit + 1 < UNITS.len() {
            rem = value % 1024;
            value /= 1024;
            unit += 1;
        }
        if unit == 0 {
            return format!("{value} B");
        }
        // One decimal from the remainder; integer math keeps this exact and wasm-friendly.
        let tenth = rem * 10 / 1024;
        format!("{value}.{tenth} {}", UNITS[unit])
    }
}

impl fmt::Display for ByteSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} B", self.0)
    }
}

/// Parses sizes like `512`, `10k`, `500M`, `4G`, `1.5GiB`. Units are binary
/// (`k` = 1024), as restic's `--exclude-larger-than` uses.
impl FromStr for ByteSize {
    type Err = TypeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let invalid = |reason| TypeError::Invalid {
            kind: "size",
            value: s.to_owned(),
            reason,
        };
        let trimmed = s.trim();
        let split = trimmed
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(trimmed.len());
        let (number, unit) = trimmed.split_at(split);
        if number.is_empty() {
            return Err(invalid("expected a number, like `4G`"));
        }
        let shift = match unit.trim().to_ascii_lowercase().as_str() {
            "" | "b" => 0,
            "k" | "kb" | "kib" => 10,
            "m" | "mb" | "mib" => 20,
            "g" | "gb" | "gib" => 30,
            "t" | "tb" | "tib" => 40,
            _ => return Err(invalid("unit must be one of B, K, M, G, T")),
        };
        let (whole, frac) = number.split_once('.').unwrap_or((number, ""));
        if whole.is_empty() && frac.is_empty() {
            return Err(invalid("expected a number, like `4G`"));
        }
        let whole: u64 = if whole.is_empty() {
            0
        } else {
            whole.parse().map_err(|_| invalid("expected a number"))?
        };
        let mut bytes = whole
            .checked_shl(shift)
            .filter(|v| v >> shift == whole)
            .ok_or_else(|| invalid("too large"))?;
        if !frac.is_empty() {
            if frac.len() > 6 || !frac.bytes().all(|b| b.is_ascii_digit()) {
                return Err(invalid("expected at most six decimals"));
            }
            let digits: u64 = frac.parse().map_err(|_| invalid("expected a number"))?;
            let scale = 10u64.pow(frac.len() as u32);
            bytes += (digits << shift) / scale;
        }
        Ok(Self(bytes))
    }
}

/// How many snapshots to keep per period. Unset periods keep nothing extra.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Retention {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hourly: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekly: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yearly: Option<u32>,
}

impl fmt::Display for Retention {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parts = [
            (self.last, "last"),
            (self.hourly, "hourly"),
            (self.daily, "daily"),
            (self.weekly, "weekly"),
            (self.monthly, "monthly"),
            (self.yearly, "yearly"),
        ];
        let mut first = true;
        for (count, label) in parts {
            if let Some(count) = count {
                if !first {
                    f.write_str(", ")?;
                }
                write!(f, "{count} {label}")?;
                first = false;
            }
        }
        if first {
            f.write_str("nothing")?;
        }
        Ok(())
    }
}

/// Seconds since the Unix epoch. Pure crates take the current time as a value
/// of this type instead of reading a clock.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct UnixTime(i64);

impl UnixTime {
    pub const fn from_secs(secs: i64) -> Self {
        Self(secs)
    }

    pub const fn as_secs(self) -> i64 {
        self.0
    }

    /// The time `age` before this one.
    pub const fn minus(self, age: Age) -> Self {
        Self(self.0.saturating_sub(age.as_secs() as i64))
    }
}

/// A length of time, as used by `older:` and `newer:` (`30d`, `12h`, `2w`).
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct Age(u64);

impl Age {
    pub const fn from_secs(secs: u64) -> Self {
        Self(secs)
    }

    pub const fn as_secs(self) -> u64 {
        self.0
    }
}

impl fmt::Display for Age {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const UNITS: [(u64, &str); 6] = [
            (365 * 86_400, "y"),
            (7 * 86_400, "w"),
            (86_400, "d"),
            (3_600, "h"),
            (60, "m"),
            (1, "s"),
        ];
        for (secs, unit) in UNITS {
            if self.0 >= secs && self.0.is_multiple_of(secs) {
                return write!(f, "{}{unit}", self.0 / secs);
            }
        }
        write!(f, "{}s", self.0)
    }
}

/// Parses `90s`, `15m`, `12h`, `30d`, `2w`, `1y` (365 days).
impl FromStr for Age {
    type Err = TypeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let invalid = |reason| TypeError::Invalid {
            kind: "age",
            value: s.to_owned(),
            reason,
        };
        let trimmed = s.trim();
        let split = trimmed
            .find(|c: char| !c.is_ascii_digit())
            .ok_or_else(|| invalid("needs a unit: s, m, h, d, w or y"))?;
        let (number, unit) = trimmed.split_at(split);
        let number: u64 = number
            .parse()
            .map_err(|_| invalid("expected a whole number, like `30d`"))?;
        let unit_secs = match unit {
            "s" => 1,
            "m" => 60,
            "h" => 3_600,
            "d" => 86_400,
            "w" => 7 * 86_400,
            "y" => 365 * 86_400,
            _ => return Err(invalid("unit must be one of s, m, h, d, w, y")),
        };
        number
            .checked_mul(unit_secs)
            .map(Self)
            .ok_or_else(|| invalid("too large"))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn hostnames_make_device_ids() {
        for (hostname, id) in [
            ("laptop", "laptop"),
            ("Anna's MacBook.local", "Anna-s-MacBook"),
            ("desk.example.org", "desk"),
            ("", "device"),
            (".hidden", "device"),
        ] {
            assert_eq!(super::DeviceId::from_hostname(hostname).as_str(), id);
        }
    }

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

    #[test]
    fn byte_size_parses_binary_units() {
        let parse = |s: &str| s.parse::<ByteSize>().map(ByteSize::as_bytes);
        assert_eq!(parse("512"), Ok(512));
        assert_eq!(parse("10k"), Ok(10 * 1024));
        assert_eq!(parse("4G"), Ok(4 << 30));
        assert_eq!(parse("4GiB"), Ok(4 << 30));
        assert_eq!(parse("1.5M"), Ok(3 << 19));
        assert!(parse("4X").is_err());
        assert!(parse("G").is_err());
        assert!(parse("99999999999T").is_err());
    }

    #[test]
    fn byte_size_human() {
        assert_eq!(ByteSize::from_bytes(512).human(), "512 B");
        assert_eq!(ByteSize::from_bytes(1536).human(), "1.5 KiB");
        assert_eq!(ByteSize::from_bytes(4 << 30).human(), "4.0 GiB");
    }

    #[test]
    fn age_parses_and_formats() {
        let age: Age = "30d".parse().unwrap();
        assert_eq!(age.as_secs(), 30 * 86_400);
        assert_eq!(age.to_string(), "30d");
        assert_eq!("2w".parse::<Age>().unwrap().to_string(), "2w");
        assert_eq!("90s".parse::<Age>().unwrap().to_string(), "90s");
        assert!("30".parse::<Age>().is_err());
        assert!("d".parse::<Age>().is_err());
        assert!("3x".parse::<Age>().is_err());
        assert_eq!(
            UnixTime::from_secs(100).minus(Age::from_secs(30)),
            UnixTime::from_secs(70)
        );
    }
}
