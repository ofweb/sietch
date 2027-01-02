//! What a receive does to its copies: from the versions it wants, the
//! copies it holds and what is on disk now, which to fetch, remove
//! or forget, and which files are in the way.
//!
//! Only a tracked file whose metadata and contents still match is ours.

use std::collections::BTreeMap;

use sietch_types::{PlanId, UnixTime};

/// A version of the other device's file that a receive wants here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    /// Where the copy goes here.
    pub target: String,
    /// The file on the other device.
    pub source: String,
    /// The plan whose latest run holds this version.
    pub plan: PlanId,
    pub since_run: u64,
    pub size: u64,
    pub mtime: Option<UnixTime>,
}

/// A copy a receive put here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub target: String,
    pub source: String,
    pub size: u64,
    pub mtime: Option<UnixTime>,
    /// Legacy rows have no verified contents.
    pub sha256: Option<[u8; 32]>,
}

/// What is at a copy's place now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnDisk {
    Missing,
    File {
        sha256: [u8; 32],
        size: u64,
        mtime: Option<UnixTime>,
    },
    /// A folder, a link or anything else that isn't a plain file.
    Other,
}

/// Why a wanted copy can't be put in its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InTheWay {
    /// Something this receive didn't put there.
    NotOurs,
    /// A copy someone here changed: it is theirs now.
    Changed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Restore this version into place: it is missing, or the copy there is
    /// out of date and unchanged.
    Fetch(Wanted),
    /// The rules no longer want this copy, and it is unchanged: delete it.
    Remove(Held),
    /// Stop keeping this copy and leave what is there: it is gone, or
    /// someone changed it.
    Forget(Held),
    InTheWay {
        target: String,
        why: InTheWay,
    },
}

fn same(size: u64, mtime: Option<UnixTime>, other_size: u64, other: Option<UnixTime>) -> bool {
    size == other_size && mtime == other
}

impl Held {
    pub fn unchanged(&self, disk: OnDisk) -> bool {
        matches!(disk, OnDisk::File { size, mtime, sha256 }
            if self.sha256 == Some(sha256) && same(size, mtime, self.size, self.mtime))
    }
}

/// The steps that bring the copies held up to what is wanted, by target.
/// A receive never writes over or deletes a file it didn't put there, or a
/// copy someone changed.
pub fn steps(wanted: Vec<Wanted>, held: Vec<Held>, disk: impl Fn(&str) -> OnDisk) -> Vec<Step> {
    let mut by_target: BTreeMap<String, (Option<Wanted>, Option<Held>)> = BTreeMap::new();
    for want in wanted {
        let target = want.target.clone();
        by_target.entry(target).or_default().0 = Some(want);
    }
    for copy in held {
        let target = copy.target.clone();
        by_target.entry(target).or_default().1 = Some(copy);
    }
    let mut out = Vec::new();
    for (target, (want, copy)) in by_target {
        let on_disk = disk(&target);
        match (want, copy) {
            // A copy deleted here comes back: copies follow the other
            // device, not what is done to them here.
            (Some(want), _) if on_disk == OnDisk::Missing => out.push(Step::Fetch(want)),
            (Some(want), Some(copy)) if copy.unchanged(on_disk) => {
                let current = copy.source == want.source
                    && same(copy.size, copy.mtime, want.size, want.mtime);
                if !current {
                    out.push(Step::Fetch(want));
                }
            }
            (Some(_), Some(copy)) => {
                out.push(Step::Forget(copy));
                out.push(Step::InTheWay {
                    target,
                    why: InTheWay::Changed,
                });
            }
            (Some(_), None) => out.push(Step::InTheWay {
                target,
                why: InTheWay::NotOurs,
            }),
            (None, Some(copy)) if copy.unchanged(on_disk) => out.push(Step::Remove(copy)),
            (None, Some(copy)) => out.push(Step::Forget(copy)),
            (None, None) => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(secs: i64) -> Option<UnixTime> {
        Some(UnixTime::from_secs(secs))
    }

    fn want(name: &str, size: u64, mtime: i64) -> Wanted {
        Wanted {
            target: format!("/here/{name}"),
            source: format!("/there/{name}"),
            plan: PlanId::new("photos").unwrap(),
            since_run: 1,
            size,
            mtime: t(mtime),
        }
    }

    fn held(name: &str, size: u64, mtime: i64) -> Held {
        Held {
            sha256: Some([1; 32]),
            target: format!("/here/{name}"),
            source: format!("/there/{name}"),
            size,
            mtime: t(mtime),
        }
    }

    fn file(size: u64, mtime: i64) -> OnDisk {
        OnDisk::File {
            sha256: [1; 32],
            size,
            mtime: t(mtime),
        }
    }

    fn run(wanted: Vec<Wanted>, held: Vec<Held>, disk: &[(&str, OnDisk)]) -> Vec<Step> {
        steps(wanted, held, |target| {
            disk.iter()
                .find(|(name, _)| format!("/here/{name}") == target)
                .map_or(OnDisk::Missing, |(_, d)| *d)
        })
    }

    #[test]
    fn new_and_changed_versions_are_fetched_and_current_ones_left_alone() {
        let steps = run(
            vec![want("a", 1, 10), want("b", 2, 20), want("c", 3, 30)],
            vec![held("b", 2, 15), held("c", 3, 30)],
            &[("b", file(2, 15)), ("c", file(3, 30))],
        );
        assert_eq!(
            steps,
            [Step::Fetch(want("a", 1, 10)), Step::Fetch(want("b", 2, 20))]
        );
    }

    #[test]
    fn copies_no_longer_wanted_are_removed_unless_changed_or_gone() {
        let steps = run(
            vec![],
            vec![held("a", 1, 10), held("b", 2, 20), held("c", 3, 30)],
            &[("a", file(1, 10)), ("b", file(9, 20))],
        );
        assert_eq!(
            steps,
            [
                Step::Remove(held("a", 1, 10)),
                Step::Forget(held("b", 2, 20)),
                Step::Forget(held("c", 3, 30)),
            ]
        );
    }

    #[test]
    fn files_in_the_way_are_never_written_over() {
        let steps = run(
            vec![
                want("mine", 1, 10),
                want("edited", 2, 20),
                want("dir", 3, 30),
            ],
            vec![held("edited", 2, 20)],
            &[
                ("mine", file(5, 50)),
                ("edited", file(2, 21)),
                ("dir", OnDisk::Other),
            ],
        );
        assert_eq!(
            steps,
            [
                Step::InTheWay {
                    target: "/here/dir".into(),
                    why: InTheWay::NotOurs
                },
                Step::Forget(held("edited", 2, 20)),
                Step::InTheWay {
                    target: "/here/edited".into(),
                    why: InTheWay::Changed
                },
                Step::InTheWay {
                    target: "/here/mine".into(),
                    why: InTheWay::NotOurs
                },
            ]
        );
    }

    #[test]
    fn matching_metadata_does_not_establish_ownership() {
        let steps = run(vec![want("a", 1, 10)], vec![], &[("a", file(1, 10))]);
        assert_eq!(
            steps,
            [Step::InTheWay {
                target: "/here/a".into(),
                why: InTheWay::NotOurs
            }]
        );
        for sha256 in [None, Some([2; 32])] {
            let copy = Held {
                sha256,
                ..held("a", 1, 10)
            };
            assert_eq!(
                run(vec![], vec![copy.clone()], &[("a", file(1, 10))]),
                [Step::Forget(copy)]
            );
        }
    }

    #[test]
    fn a_copy_deleted_here_comes_back() {
        let steps = run(vec![want("a", 1, 10)], vec![held("a", 1, 10)], &[]);
        assert_eq!(steps, [Step::Fetch(want("a", 1, 10))]);
    }
}
