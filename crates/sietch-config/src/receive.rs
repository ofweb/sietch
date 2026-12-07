//! `[[receive]]`: copies of another device's files, kept here.

use serde::{Deserialize, Serialize};
use sietch_rules::{Matcher, MatcherSpec, expand_home, is_within, normalize};
use sietch_types::DeviceId;

/// A receive rule as written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiveSpec {
    /// Names the receive in the CLI, the UI and the inbox; unique.
    pub name: String,
    /// The device whose files are copied.
    pub from: DeviceId,
    /// Which of its files, in its own paths, written in full.
    #[serde(rename = "match")]
    pub matcher: MatcherSpec,
    /// Where the copies go here: it takes the place of the folder the match
    /// starts from.
    pub into: String,
    #[serde(default = "enabled", skip_serializing_if = "is_enabled")]
    pub enabled: bool,
}

const fn enabled() -> bool {
    true
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
const fn is_enabled(value: &bool) -> bool {
    *value
}

/// A checked receive rule.
#[derive(Debug, Clone)]
pub struct Receive {
    pub spec: ReceiveSpec,
    pub matcher: Matcher,
    /// The folder on the other device the match starts from.
    pub folder: String,
    /// Where its copies go here: absolute and normalised.
    pub into: String,
}

impl Receive {
    /// Checks `spec`, with `~` in `into` meaning `home`.
    pub fn new(spec: ReceiveSpec, home: &str) -> Result<Self, String> {
        if spec.name.trim().is_empty() {
            return Err("a receive needs a name".to_owned());
        }
        let matcher = Matcher::for_catalog(&spec.matcher)
            .map_err(|err| format!("`{}`: {}", err.expression, err.reason))?;
        let folder = match matcher.scope().as_deref() {
            Some([folder]) if folder != "/" => folder.clone(),
            _ => {
                return Err(format!(
                    "`{}` must start from one folder, like `glob:/home/anna/Pictures/**`, \
                     which `into` then takes the place of",
                    spec.matcher
                ));
            }
        };
        let into = normalize(&expand_home(&spec.into, home)).ok_or_else(|| {
            format!(
                "`into` must be a folder here, starting with `/` or `~/`, not `{}`",
                spec.into
            )
        })?;
        if into == "/" || into == home.trim_end_matches('/') {
            return Err(format!(
                "`into` can't be `{}`: copies go in a folder of their own",
                spec.into
            ));
        }
        Ok(Self {
            spec,
            matcher,
            folder,
            into,
        })
    }

    pub fn name(&self) -> &str {
        &self.spec.name
    }

    /// Where the copy of the other device's `path` goes here, if it is
    /// inside the folder this receive starts from.
    pub fn target(&self, path: &str) -> Option<String> {
        if !is_within(path, &self.folder) {
            return None;
        }
        let below = &path[self.folder.len()..];
        Some(format!("{}{below}", self.into))
    }

    /// Whether `other` puts copies where this one does.
    pub fn overlaps(&self, other: &Self) -> bool {
        is_within(&self.into, &other.into) || is_within(&other.into, &self.into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(matcher: &str, into: &str) -> ReceiveSpec {
        ReceiveSpec {
            name: "photos".to_owned(),
            from: DeviceId::new("desk").unwrap(),
            matcher: MatcherSpec::Expr(matcher.to_owned()),
            into: into.to_owned(),
            enabled: true,
        }
    }

    #[test]
    fn into_takes_the_place_of_the_folder_the_match_starts_from() {
        let receive = Receive::new(
            spec("glob:/home/anna/Pictures/family/**", "~/Family/Photos"),
            "/home/u",
        )
        .unwrap();
        assert_eq!(receive.folder, "/home/anna/Pictures/family");
        assert_eq!(receive.into, "/home/u/Family/Photos");
        assert_eq!(
            receive.target("/home/anna/Pictures/family/2024/beach.jpg"),
            Some("/home/u/Family/Photos/2024/beach.jpg".to_owned())
        );
        assert_eq!(receive.target("/home/anna/Pictures/familyx/a.jpg"), None);
    }

    #[test]
    fn a_receive_needs_one_folder_and_a_place_of_its_own() {
        let err = |m: &str, into: &str| Receive::new(spec(m, into), "/home/u").unwrap_err();
        assert!(err("name:*.jpg", "~/P").contains("one folder"));
        assert!(err("glob:/**", "~/P").contains("one folder"));
        assert!(err("glob:/a/**", "P").contains("starting with"));
        assert!(err("glob:/a/**", "~").contains("folder of their own"));
        assert!(err("glob:~/a/**", "~/P").contains("in full"));
        let a = Receive::new(spec("glob:/a/**", "~/P"), "/home/u").unwrap();
        let b = Receive::new(spec("glob:/b/**", "~/P/b"), "/home/u").unwrap();
        let c = Receive::new(spec("glob:/c/**", "~/Q"), "/home/u").unwrap();
        assert!(a.overlaps(&b));
        assert!(!a.overlaps(&c));
    }
}
