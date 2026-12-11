//! Mass changes: a run that changed or lost a large share of the plan's
//! files is held, so cleanup keeps what came before it until someone looks
//! ([ADR 0017](../../.workflow/decisions/adr/0017-held-runs-and-alerts.md)).

use serde::{Deserialize, Serialize};

use crate::Counts;

/// When a run is held: at least `share` percent of the files the plan had
/// changed or went, and at least `files` of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct HoldRule {
    pub share: u8,
    pub files: u64,
}

impl Default for HoldRule {
    fn default() -> Self {
        Self {
            share: 50,
            files: 20,
        }
    }
}

/// Why a run is held: how many of the files the plan had before it changed
/// and went. Files that couldn't be read went from the snapshot, so they
/// count as gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Hold {
    pub changed: u64,
    pub removed: u64,
    /// The files the plan had before the run.
    pub before: u64,
}

impl Hold {
    /// The share of the files before that changed or went, in percent.
    pub const fn percent(&self) -> u64 {
        if self.before == 0 {
            return 0;
        }
        (self.changed + self.removed) * 100 / self.before
    }
}

/// Whether a run with these counts is held. A plan's first run changes
/// nothing, so it never is; a share of 0 holds nothing.
pub const fn hold(counts: &Counts, rule: HoldRule) -> Option<Hold> {
    let before = counts.files + counts.files_removed - counts.files_new;
    let affected = counts.files_changed + counts.files_removed;
    if rule.share == 0 || before == 0 || affected < rule.files || affected == 0 {
        return None;
    }
    // Multiplying keeps it exact: 50% of 3 files is 1.5, and 1 isn't enough.
    if affected * 100 < before * rule.share as u64 {
        return None;
    }
    Some(Hold {
        changed: counts.files_changed,
        removed: counts.files_removed,
        before,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(before: u64, changed: u64, removed: u64, new: u64) -> Counts {
        Counts {
            files: before - removed + new,
            bytes: 0,
            files_new: new,
            files_changed: changed,
            files_removed: removed,
        }
    }

    const RULE: HoldRule = HoldRule {
        share: 50,
        files: 5,
    };

    #[test]
    fn half_the_files_changed_or_gone_is_held() {
        assert_eq!(
            hold(&counts(100, 30, 20, 7), RULE),
            Some(Hold {
                changed: 30,
                removed: 20,
                before: 100
            })
        );
        assert_eq!(hold(&counts(100, 30, 20, 7), RULE).unwrap().percent(), 50);
    }

    #[test]
    fn less_than_the_share_is_not() {
        assert_eq!(hold(&counts(100, 30, 19, 0), RULE), None);
        // 1 of 3 is short of half, not rounded up to it.
        assert_eq!(
            hold(
                &counts(3, 1, 0, 0),
                HoldRule {
                    share: 50,
                    files: 1
                }
            ),
            None
        );
    }

    #[test]
    fn fewer_files_than_the_least_are_not() {
        assert_eq!(hold(&counts(8, 4, 0, 0), RULE), None);
        assert!(hold(&counts(8, 5, 0, 0), RULE).is_some());
    }

    #[test]
    fn new_files_do_not_count() {
        assert_eq!(hold(&counts(10, 0, 0, 1000), RULE), None);
    }

    #[test]
    fn a_first_run_and_a_share_of_zero_hold_nothing() {
        assert_eq!(hold(&counts(0, 0, 0, 500), RULE), None);
        assert_eq!(
            hold(&counts(100, 100, 0, 0), HoldRule { share: 0, files: 0 }),
            None
        );
    }

    #[test]
    fn everything_gone_is_held() {
        assert_eq!(hold(&counts(40, 0, 40, 0), RULE).unwrap().percent(), 100);
    }
}
