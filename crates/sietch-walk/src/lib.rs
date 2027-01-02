//! The parallel walk: reads folders, gathers metadata for the rule engine, and
//! builds the preview tree.
//!
//! Each folder is evaluated before it's read, so folders the rules leave out
//! (and that no later include rule could reach into) are never listed.
//! Subfolders are walked in parallel with rayon.

use std::fs::{self, Metadata};
use std::path::Path;
use std::sync::Arc;

use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use rayon::prelude::*;
use sietch_rules::{
    Coverage, Engine, EvalContext, FileKind, FileMeta, MarkerSet, Outcome, PlanMask, Preview,
    PreviewBuilder, PreviewNode, ancestry, file_name,
};
use sietch_types::{ByteSize, UnixTime};

/// `.gitignore` files in effect for a folder, outermost first.
#[derive(Debug, Clone, Default)]
struct Gitignores(Vec<Arc<Gitignore>>);

impl Gitignores {
    /// Whether the innermost `.gitignore` with an opinion ignores `path`.
    fn ignores(&self, path: &str, is_dir: bool) -> bool {
        for gitignore in self.0.iter().rev() {
            match gitignore.matched(path, is_dir) {
                Match::Ignore(_) => return true,
                Match::Whitelist(_) => return false,
                Match::None => {}
            }
        }
        false
    }

    /// Adds `dir/.gitignore`, if there is one.
    fn enter(&self, dir: &str) -> Self {
        let file = Path::new(dir).join(".gitignore");
        if !file.is_file() {
            return self.clone();
        }
        let mut builder = GitignoreBuilder::new(dir);
        // A broken line only loses that pattern; the rest still applies.
        let _ = builder.add(&file);
        match builder.build() {
            Ok(gitignore) => {
                let mut next = self.clone();
                next.0.push(Arc::new(gitignore));
                next
            }
            Err(_) => self.clone(),
        }
    }
}

/// Metadata for a path, owning its path, for explain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathInfo {
    pub path: String,
    pub kind: FileKind,
    pub size: ByteSize,
    pub mtime: Option<UnixTime>,
    pub markers: MarkerSet,
    pub gitignored: bool,
    /// Whether the path exists. When it doesn't, only the path and kind are
    /// known.
    pub exists: bool,
}

impl PathInfo {
    pub fn meta(&self) -> FileMeta<'_> {
        FileMeta {
            path: &self.path,
            kind: self.kind,
            size: self.size,
            mtime: self.mtime,
            markers: self.markers,
            gitignored: self.gitignored,
        }
    }
}

fn kind_of(meta: &Metadata) -> FileKind {
    let file_type = meta.file_type();
    if file_type.is_dir() {
        FileKind::Dir
    } else if file_type.is_symlink() {
        FileKind::Symlink
    } else {
        // Sockets, pipes and devices are treated as files: restic records
        // them, and the rules have no separate word for them.
        FileKind::File
    }
}

fn markers_of(engine: &Engine, dir: &str) -> MarkerSet {
    let mut set = MarkerSet::EMPTY;
    for (idx, marker) in engine.markers().iter().enumerate() {
        if fs::symlink_metadata(Path::new(dir).join(marker)).is_ok() {
            set.insert(idx);
        }
    }
    set
}

fn child_path(dir: &str, name: &str) -> String {
    if dir == "/" {
        format!("/{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// Walks folders and evaluates every path in them.
#[derive(Clone, Copy)]
pub struct Walker<'e> {
    builder: PreviewBuilder<'e>,
    skip: &'e [String],
    cancelled: Option<&'e (dyn Fn() -> bool + Sync)>,
    ctx: EvalContext,
}

impl<'e> Walker<'e> {
    /// `plan` narrows the preview to one plan (an index into
    /// [`Engine::plans`]).
    pub const fn new(engine: &'e Engine, ctx: EvalContext, plan: Option<usize>) -> Self {
        Self {
            builder: PreviewBuilder::new(engine, plan),
            skip: &[],
            cancelled: None,
            ctx,
        }
    }

    /// Avoid inspecting an unavailable mount or anything beneath it,
    /// even when the mount is nested inside a broader scan root.
    #[must_use]
    pub const fn skipping(mut self, mounts: &'e [String]) -> Self {
        self.skip = mounts;
        self
    }

    /// Stop a read-only scan when its consumer has gone away. The caller
    /// must discard partial observations when cancellation is requested.
    #[must_use]
    pub fn cancellable(mut self, check: &'e (dyn Fn() -> bool + Sync)) -> Self {
        self.cancelled = Some(check);
        self
    }

    fn cancelled(&self) -> bool {
        self.cancelled.is_some_and(|check| check())
    }

    fn skipped(&self, path: &str) -> bool {
        self.skip
            .iter()
            .any(|mount| sietch_rules::is_within(path, mount))
    }

    const fn engine(&self) -> &'e Engine {
        self.builder.engine()
    }

    fn info(&self, path: &str, meta: Option<&Metadata>, gitignores: &Gitignores) -> PathInfo {
        let Some(meta) = meta else {
            return PathInfo {
                path: path.to_owned(),
                kind: FileKind::File,
                size: ByteSize::ZERO,
                mtime: None,
                markers: MarkerSet::EMPTY,
                gitignored: false,
                exists: false,
            };
        };
        let kind = kind_of(meta);
        let is_dir = kind == FileKind::Dir;
        let engine = self.engine();
        PathInfo {
            path: path.to_owned(),
            kind,
            size: if is_dir {
                ByteSize::ZERO
            } else {
                ByteSize::from_bytes(meta.len())
            },
            mtime: mtime(meta),
            markers: if is_dir && !engine.markers().is_empty() {
                markers_of(engine, path)
            } else {
                MarkerSet::EMPTY
            },
            gitignored: engine.uses_gitignore() && gitignores.ignores(path, is_dir),
            exists: true,
        }
    }

    /// Metadata for `path` and each of its ancestors, root first: what
    /// [`Engine::explain`] needs. A path that doesn't exist is described as a
    /// file with nothing else known; its missing ancestors as folders.
    pub fn chain(&self, path: &str) -> Vec<PathInfo> {
        let parts = ancestry(path);
        let last = parts.len() - 1;
        let mut gitignores = Gitignores::default();
        let mut chain = Vec::with_capacity(parts.len());
        for (idx, part) in parts.into_iter().enumerate() {
            let meta = fs::symlink_metadata(part).ok();
            let mut info = self.info(part, meta.as_ref(), &gitignores);
            if !info.exists && idx < last {
                info.kind = FileKind::Dir;
            }
            if info.kind == FileKind::Dir && self.engine().uses_gitignore() {
                gitignores = gitignores.enter(part);
            }
            chain.push(info);
        }
        chain
    }

    /// The coverage and `.gitignore` files in effect inside `path`'s parent.
    fn context_above(&self, path: &str) -> (Coverage, Gitignores) {
        let mut cov = Coverage::default();
        let mut gitignores = Gitignores::default();
        let parts = ancestry(path);
        for part in &parts[..parts.len() - 1] {
            let meta = fs::symlink_metadata(part).ok();
            let mut info = self.info(part, meta.as_ref(), &gitignores);
            info.kind = FileKind::Dir;
            cov = self.engine().cover(&cov, &info.meta(), &self.ctx);
            if self.engine().uses_gitignore() {
                gitignores = gitignores.enter(part);
            }
        }
        (cov, gitignores)
    }

    /// Walks each of `roots` (normalised absolute paths, none inside
    /// another) and builds the preview.
    pub fn preview(&self, roots: &[String]) -> Preview {
        let nodes = roots
            .par_iter()
            .filter(|root| !self.skipped(root))
            .map(|root| {
                let node = self
                    .walk_root(root, &PreviewVisit(&self.builder))
                    .unwrap_or_else(|err| {
                        self.builder.unreadable(
                            root.clone(),
                            FileKind::Dir,
                            Outcome::NOT_SELECTED,
                            err.to_string(),
                        )
                    });
                (root.clone(), node)
            })
            .collect();
        self.builder.finish(nodes)
    }

    /// Walks each of `roots` and lists what goes to the plan at `plan` (an
    /// index into [`Engine::plans`]).
    pub fn select(&self, roots: &[String], plan: usize) -> Selection {
        self.select_any(roots, PlanMask::single(plan))
    }

    /// Take the union in a single traversal. A path selected for multiple
    /// destinations appears only once.
    pub fn select_any(&self, roots: &[String], plans: PlanMask) -> Selection {
        let visit = SelectVisit { plans };
        let found: Vec<(&String, Result<Found, std::io::Error>)> = roots
            .par_iter()
            .filter(|root| !self.skipped(root))
            .map(|root| (root, self.walk_root(root, &visit)))
            .collect();
        let mut selection = Selection::default();
        for (root, found) in found {
            match found {
                Ok(found) => {
                    if !found.paths.is_empty() {
                        selection.roots.push(root.clone());
                    }
                    selection.paths.extend(found.paths);
                    selection.unreadable.extend(found.unreadable);
                }
                Err(err) => selection.unreadable.push((root.clone(), err.to_string())),
            }
        }
        selection
    }

    fn walk_root<V: Visit>(&self, root: &str, visit: &V) -> std::io::Result<V::Node> {
        if self.cancelled() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let (cov, gitignores) = self.context_above(root);
        let meta = fs::symlink_metadata(root)?;
        Ok(self.walk(root, &meta, &cov, &gitignores, visit))
    }

    fn walk<V: Visit>(
        &self,
        path: &str,
        meta: &Metadata,
        parent: &Coverage,
        gitignores: &Gitignores,
        visit: &V,
    ) -> V::Node {
        if self.cancelled() {
            return visit.unreadable(
                path,
                FileKind::Dir,
                Outcome::NOT_SELECTED,
                "Scan cancelled".into(),
            );
        }
        let info = self.info(path, Some(meta), gitignores);
        let engine = self.engine();
        if info.kind != FileKind::Dir {
            let outcome = engine.outcome(parent, &info.meta(), &self.ctx);
            return visit.file(&info, outcome);
        }

        let cov = engine.cover(parent, &info.meta(), &self.ctx);
        let outcome = engine.outcome_of(&cov);
        if !engine.should_descend(path, &outcome) {
            return visit.not_walked(path, outcome);
        }
        let entries = match fs::read_dir(path) {
            Ok(entries) => entries,
            Err(err) => return visit.unreadable(path, FileKind::Dir, outcome, err.to_string()),
        };
        let inner = if engine.uses_gitignore() {
            gitignores.enter(path)
        } else {
            gitignores.clone()
        };

        let mut children = Vec::new();
        let mut dirs = Vec::new();
        for entry in entries {
            if self.cancelled() {
                return visit.unreadable(path, FileKind::Dir, outcome, "Scan cancelled".into());
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(err) => {
                    children.push(visit.unreadable(path, FileKind::File, outcome, err.to_string()));
                    continue;
                }
            };
            // Names that aren't UTF-8 are shown and matched with U+FFFD in
            // place of the bad bytes.
            let child = child_path(path, &entry.file_name().to_string_lossy());
            if self.skipped(&child) {
                continue;
            }
            match entry.metadata() {
                Ok(meta) if meta.is_dir() => dirs.push((child, meta)),
                Ok(meta) => {
                    let info = self.info(&child, Some(&meta), &inner);
                    let child_outcome = engine.outcome(&cov, &info.meta(), &self.ctx);
                    children.push(visit.file(&info, child_outcome));
                }
                Err(err) => children.push(visit.unreadable(
                    &child,
                    FileKind::File,
                    outcome,
                    err.to_string(),
                )),
            }
        }
        children.par_extend(
            dirs.into_par_iter()
                .map(|(child, meta)| self.walk(&child, &meta, &cov, &inner, visit)),
        );
        visit.dir(&info, outcome, children)
    }
}

/// What a walk makes of each path it meets.
trait Visit: Sync {
    type Node: Send;
    fn file(&self, info: &PathInfo, outcome: Outcome) -> Self::Node;
    fn dir(&self, info: &PathInfo, outcome: Outcome, children: Vec<Self::Node>) -> Self::Node;
    /// A folder the rules leave out entirely, so it wasn't read.
    fn not_walked(&self, path: &str, outcome: Outcome) -> Self::Node;
    /// For an entry of a folder that couldn't be read, `path` is the folder.
    fn unreadable(&self, path: &str, kind: FileKind, outcome: Outcome, error: String)
    -> Self::Node;
}

struct PreviewVisit<'b, 'e>(&'b PreviewBuilder<'e>);

impl Visit for PreviewVisit<'_, '_> {
    type Node = PreviewNode;

    fn file(&self, info: &PathInfo, outcome: Outcome) -> PreviewNode {
        let name = file_name(&info.path).to_owned();
        self.0.file(name, info.kind, info.size, outcome)
    }

    fn dir(&self, info: &PathInfo, outcome: Outcome, children: Vec<PreviewNode>) -> PreviewNode {
        self.0
            .dir(file_name(&info.path).to_owned(), outcome, children)
    }

    fn not_walked(&self, path: &str, outcome: Outcome) -> PreviewNode {
        self.0.not_walked(file_name(path).to_owned(), outcome)
    }

    fn unreadable(
        &self,
        path: &str,
        kind: FileKind,
        outcome: Outcome,
        error: String,
    ) -> PreviewNode {
        self.0
            .unreadable(file_name(path).to_owned(), kind, outcome, error)
    }
}

/// The paths a walk selected for one plan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    /// The walk's roots that hold anything selected.
    pub roots: Vec<String>,
    /// Selected files, folders and symlinks, in no particular order. A
    /// selected folder's contents are listed too, as far as they're
    /// selected themselves.
    pub paths: Vec<String>,
    /// Paths that couldn't be read, and why.
    pub unreadable: Vec<(String, String)>,
}

#[derive(Default)]
struct Found {
    paths: Vec<String>,
    unreadable: Vec<(String, String)>,
}

struct SelectVisit {
    plans: PlanMask,
}

impl Visit for SelectVisit {
    type Node = Found;

    fn file(&self, info: &PathInfo, outcome: Outcome) -> Found {
        let mut found = Found::default();
        if outcome.plans.intersects(self.plans) {
            found.paths.push(info.path.clone());
        }
        found
    }

    fn dir(&self, info: &PathInfo, outcome: Outcome, children: Vec<Found>) -> Found {
        let mut found = self.file(info, outcome);
        for child in children {
            found.paths.extend(child.paths);
            found.unreadable.extend(child.unreadable);
        }
        found
    }

    fn not_walked(&self, path: &str, outcome: Outcome) -> Found {
        // Only folders whose contents can't be selected are skipped, but the
        // folder itself may still be.
        let mut found = Found::default();
        if outcome.plans.intersects(self.plans) {
            found.paths.push(path.to_owned());
        }
        found
    }

    fn unreadable(&self, path: &str, _kind: FileKind, _outcome: Outcome, error: String) -> Found {
        // Folders are only read where something could be selected, so every
        // failure may have lost something.
        Found {
            paths: Vec::new(),
            unreadable: vec![(path.to_owned(), error)],
        }
    }
}

/// The modification time in whole seconds, before or after 1970.
fn mtime(meta: &Metadata) -> Option<UnixTime> {
    let modified = meta.modified().ok()?;
    let secs = match modified.duration_since(std::time::UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_secs()).ok()?,
        Err(before) => -i64::try_from(before.duration().as_secs()).ok()?,
    };
    Some(UnixTime::from_secs(secs))
}
