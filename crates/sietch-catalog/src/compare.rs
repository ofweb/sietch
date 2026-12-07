//! Two runs side by side: which paths one has that the other doesn't, and
//! which both have in different versions.

use std::cmp::Ordering;

/// A path that differs between two listings: its entry in each, `None`
/// where it's missing. Never both `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Differs<V> {
    pub path: String,
    pub before: Option<V>,
    pub after: Option<V>,
}

/// The paths that differ between `before` and `after`, sorted by path.
/// Both must be sorted by path with no path twice; `same` says whether two
/// entries for one path are the same version.
pub fn compare<V>(
    before: Vec<(String, V)>,
    after: Vec<(String, V)>,
    same: impl Fn(&V, &V) -> bool,
) -> Vec<Differs<V>> {
    let mut out = Vec::new();
    let mut before = before.into_iter().peekable();
    let mut after = after.into_iter().peekable();
    loop {
        let order = match (before.peek(), after.peek()) {
            (None, None) => break,
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (Some((b, _)), Some((a, _))) => b.cmp(a),
        };
        match order {
            Ordering::Less => {
                if let Some((path, old)) = before.next() {
                    out.push(Differs {
                        path,
                        before: Some(old),
                        after: None,
                    });
                }
            }
            Ordering::Greater => {
                if let Some((path, new)) = after.next() {
                    out.push(Differs {
                        path,
                        before: None,
                        after: Some(new),
                    });
                }
            }
            Ordering::Equal => {
                if let (Some((path, old)), Some((_, new))) = (before.next(), after.next())
                    && !same(&old, &new)
                {
                    out.push(Differs {
                        path,
                        before: Some(old),
                        after: Some(new),
                    });
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(entries: &[(&str, u32)]) -> Vec<(String, u32)> {
        entries.iter().map(|(p, v)| ((*p).to_owned(), *v)).collect()
    }

    fn summary(diffs: &[Differs<u32>]) -> Vec<(&str, Option<u32>, Option<u32>)> {
        diffs
            .iter()
            .map(|d| (d.path.as_str(), d.before, d.after))
            .collect()
    }

    #[test]
    fn added_removed_and_changed_in_path_order() {
        let before = listing(&[("/a", 1), ("/b", 1), ("/c", 1), ("/e", 3)]);
        let after = listing(&[("/a", 1), ("/b", 2), ("/d", 1), ("/e", 3), ("/f", 1)]);
        let diffs = compare(before, after, |x, y| x == y);
        assert_eq!(
            summary(&diffs),
            [
                ("/b", Some(1), Some(2)),
                ("/c", Some(1), None),
                ("/d", None, Some(1)),
                ("/f", None, Some(1)),
            ]
        );
    }

    #[test]
    fn one_side_empty() {
        let some = listing(&[("/a", 1), ("/b", 2)]);
        assert_eq!(
            summary(&compare(Vec::new(), some.clone(), |x, y| x == y)),
            [("/a", None, Some(1)), ("/b", None, Some(2))]
        );
        assert_eq!(
            summary(&compare(some, Vec::new(), |x, y| x == y)),
            [("/a", Some(1), None), ("/b", Some(2), None)]
        );
        assert!(compare::<u32>(Vec::new(), Vec::new(), |x, y| x == y).is_empty());
    }

    #[test]
    fn the_same_versions_differ_in_nothing() {
        let both = listing(&[("/a", 1), ("/a/b", 2)]);
        assert!(compare(both.clone(), both, |x, y| x == y).is_empty());
    }
}
