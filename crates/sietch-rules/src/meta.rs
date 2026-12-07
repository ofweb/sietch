//! What the engine knows about a path: metadata gathered by the walk, never
//! read here.

use serde::{Deserialize, Serialize};
use sietch_types::{ByteSize, UnixTime};

/// Kind of filesystem entry inspected by the rule engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "EntryKind"))]
pub enum FileKind {
    File,
    Dir,
    Symlink,
}

impl FileKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Dir => "dir",
            Self::Symlink => "symlink",
        }
    }
}

/// Which of the engine's marker files a folder contains, as a bit per entry
/// of [`crate::Engine::markers`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct MarkerSet(u64);

impl MarkerSet {
    pub const EMPTY: Self = Self(0);

    pub fn insert(&mut self, index: usize) {
        self.0 |= 1 << index;
    }

    pub const fn contains(self, index: usize) -> bool {
        self.0 & (1 << index) != 0
    }
}

/// Metadata for one path. The path is absolute, uses `/`, and has no trailing
/// slash (except the root itself).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileMeta<'a> {
    pub path: &'a str,
    pub kind: FileKind,
    pub size: ByteSize,
    /// `None` when unknown (a path that doesn't exist, or a rule test without
    /// an `age`); age matchers then don't match.
    pub mtime: Option<UnixTime>,
    /// Only meaningful for folders.
    pub markers: MarkerSet,
    pub gitignored: bool,
}

impl<'a> FileMeta<'a> {
    /// A path with nothing known about it but its kind.
    pub const fn bare(path: &'a str, kind: FileKind) -> Self {
        Self {
            path,
            kind,
            size: ByteSize::ZERO,
            mtime: None,
            markers: MarkerSet::EMPTY,
            gitignored: false,
        }
    }

    /// The last path component (`/` for the root).
    pub fn name(&self) -> &'a str {
        file_name(self.path)
    }
}

/// The last component of a normalised absolute path.
pub fn file_name(path: &str) -> &str {
    match path.rfind('/') {
        Some(idx) if idx + 1 < path.len() => &path[idx + 1..],
        _ => path,
    }
}

/// Values evaluation needs from outside, passed in so the engine stays pure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EvalContext {
    pub now: UnixTime,
}

/// Whether `path` is `ancestor` or lies inside it, comparing whole components.
pub fn is_within(path: &str, ancestor: &str) -> bool {
    if ancestor == "/" {
        return path.starts_with('/');
    }
    path.strip_prefix(ancestor)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Splits a normalised absolute path into itself and its ancestors, root first:
/// `/a/b` gives `["/", "/a", "/a/b"]`.
pub fn ancestry(path: &str) -> Vec<&str> {
    let mut out = vec!["/"];
    for (idx, ch) in path.char_indices().skip(1) {
        if ch == '/' {
            out.push(&path[..idx]);
        }
    }
    if path != "/" {
        out.push(path);
    }
    out
}

/// Lexically normalises an absolute path: collapses `//`, `.` and `..`, and
/// drops a trailing slash. Returns `None` for a relative path.
pub fn normalize(path: &str) -> Option<String> {
    if !path.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    let mut out = String::with_capacity(path.len());
    for part in &parts {
        out.push('/');
        out.push_str(part);
    }
    if out.is_empty() {
        out.push('/');
    }
    Some(out)
}

/// Expands a leading `~` to `home`.
pub fn expand_home(path: &str, home: &str) -> String {
    if path == "~" {
        home.to_owned()
    } else if let Some(rest) = path.strip_prefix("~/") {
        format!("{}/{rest}", home.trim_end_matches('/'))
    } else {
        path.to_owned()
    }
}

/// Replaces a leading `home` with `~`, for display.
pub fn tilde(path: &str, home: &str) -> String {
    let home = home.trim_end_matches('/');
    if home.is_empty() {
        return path.to_owned();
    }
    match path.strip_prefix(home) {
        Some("") => "~".to_owned(),
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_ancestry() {
        assert_eq!(file_name("/a/b.txt"), "b.txt");
        assert_eq!(file_name("/"), "/");
        assert_eq!(ancestry("/a/b"), vec!["/", "/a", "/a/b"]);
        assert_eq!(ancestry("/"), vec!["/"]);
    }

    #[test]
    fn within_compares_components() {
        assert!(is_within("/a/b", "/a"));
        assert!(is_within("/a", "/a"));
        assert!(!is_within("/ab", "/a"));
        assert!(is_within("/x", "/"));
    }

    #[test]
    fn normalizes_paths() {
        assert_eq!(normalize("/a//b/./c/../d/").as_deref(), Some("/a/b/d"));
        assert_eq!(normalize("/..").as_deref(), Some("/"));
        assert_eq!(normalize("a/b"), None);
    }

    #[test]
    fn home_round_trips() {
        assert_eq!(expand_home("~/Documents", "/home/u"), "/home/u/Documents");
        assert_eq!(expand_home("~", "/home/u"), "/home/u");
        assert_eq!(expand_home("/etc", "/home/u"), "/etc");
        assert_eq!(tilde("/home/u/Documents", "/home/u"), "~/Documents");
        assert_eq!(tilde("/home/user2", "/home/u"), "/home/user2");
    }
}
