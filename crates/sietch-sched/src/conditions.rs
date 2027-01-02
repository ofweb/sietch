//! Conditions: when a plan waits instead of running.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A plan's `when = { ... }`: the device state it needs to run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct When {
    /// `true`: only on AC power.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ac_power: Option<bool>,
    /// `false`: only on an unmetered network.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metered: Option<bool>,
}

/// The device's state as far as it is known. `None` is unknown: a computer
/// without a battery, or without NetworkManager.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Conditions {
    pub ac_power: Option<bool>,
    pub metered: Option<bool>,
}

/// A condition that isn't met.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Unmet {
    Disconnected,
    AcPower { wanted: bool },
    Metered { wanted: bool },
}

impl fmt::Display for Unmet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Disconnected => "waiting for a disconnected drive",
            Self::AcPower { wanted: true } => "waiting for AC power",
            Self::AcPower { wanted: false } => "waiting to be on battery",
            Self::Metered { wanted: false } => "waiting for an unmetered network",
            Self::Metered { wanted: true } => "waiting for a metered network",
        })
    }
}

impl When {
    /// The first condition `now` doesn't meet. An unknown state never makes a
    /// plan wait: a desktop without a battery is always on AC power.
    pub fn unmet(self, now: Conditions) -> Option<Unmet> {
        let differs = |wanted: Option<bool>, state: Option<bool>| match (wanted, state) {
            (Some(wanted), Some(state)) if wanted != state => Some(wanted),
            _ => None,
        };
        differs(self.ac_power, now.ac_power)
            .map(|wanted| Unmet::AcPower { wanted })
            .or_else(|| differs(self.metered, now.metered).map(|wanted| Unmet::Metered { wanted }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_wait_only_for_known_unmet_conditions() {
        let when = When {
            ac_power: Some(true),
            metered: Some(false),
        };
        let state = |ac_power, metered| Conditions { ac_power, metered };
        assert_eq!(when.unmet(state(Some(true), Some(false))), None);
        assert_eq!(when.unmet(state(None, None)), None);
        assert_eq!(
            when.unmet(state(Some(false), Some(false))),
            Some(Unmet::AcPower { wanted: true })
        );
        assert_eq!(
            when.unmet(state(Some(true), Some(true))),
            Some(Unmet::Metered { wanted: false })
        );
        assert_eq!(
            when.unmet(state(Some(false), Some(true))),
            Some(Unmet::AcPower { wanted: true }),
            "the first unmet condition is reported"
        );
        assert_eq!(When::default().unmet(state(Some(false), Some(true))), None);
        assert_eq!(
            Unmet::Metered { wanted: false }.to_string(),
            "waiting for an unmetered network"
        );
    }

    #[test]
    fn when_reads_from_toml() {
        let when: When = toml::from_str("ac_power = true").unwrap();
        assert_eq!(when.ac_power, Some(true));
        assert_eq!(when.metered, None);
        assert!(toml::from_str::<When>("battery = true").is_err());
    }
}
