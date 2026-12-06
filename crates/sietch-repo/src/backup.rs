//! Backing up exactly the paths the rules selected.
//!
//! The walk is the only filter (ADR 0005): rustic gets the selected paths in
//! the depth-first order it builds trees in, and never applies excludes of
//! its own. Metadata comes from rustic's own mapping, so snapshots look the
//! same as `restic backup`'s.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    ffi::OsString,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use rustic_core::{
    BackupOptions, ErrorKind, LocalSourceSaveOptions, ParentOptions, ReadSource, ReadSourceEntry,
    ReadSourceOpen, RusticError, RusticResult, SnapshotGroupCriterion, SnapshotOptions,
    repofile::Node,
};
use sietch_types::{ByteSize, PlanId, UnixTime};

use sietch_proto::BackupSummary;

use crate::repo::{Repo, RepoError};

/// The tag that marks a snapshot as a plan's: `sietch:plan=<plan>`.
pub const PLAN_TAG: &str = "sietch:plan=";

/// What a backup should hold.
#[derive(Debug, Clone)]
pub struct BackupRequest {
    pub plan: PlanId,
    /// The folders the plan starts from: the snapshot's paths.
    pub roots: Vec<String>,
    /// Every selected path: absolute, `/`-separated, in any order. Their
    /// folders are added, so a file kept inside a left-out folder still has
    /// a place in the snapshot.
    pub paths: Vec<String>,
    /// The snapshot's time; now if not given.
    pub time: Option<UnixTime>,
    /// The snapshot's host: the device id, so a device keeps its snapshots
    /// when its hostname changes. The hostname if not given.
    pub host: Option<String>,
}

/// Live counts while a backup runs, for progress output.
#[derive(Debug, Default)]
pub struct Progress {
    files_read: AtomicU64,
    bytes_read: AtomicU64,
    vanished: AtomicU64,
    /// The part of `vanished` rustic also counts as errors.
    vanished_at_open: AtomicU64,
    current: Mutex<String>,
    limit: Option<ReadLimit>,
}

/// At most `per_second` bytes read a second, on average since the start.
#[derive(Debug)]
struct ReadLimit {
    per_second: u64,
    started: Instant,
}

impl ReadLimit {
    /// Sleeps until reading `total` bytes is within the limit.
    fn wait_for(&self, total: u64) {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a delay doesn't need every byte"
        )]
        let due = Duration::from_secs_f64(total as f64 / self.per_second.max(1) as f64);
        if let Some(early) = due.checked_sub(self.started.elapsed()) {
            std::thread::sleep(early);
        }
    }
}

impl Progress {
    /// Counts like [`Progress::default`], and slows reading to at most
    /// `bytes_per_second`: tests use it to keep a backup running long enough
    /// to cancel or kill it.
    pub fn limited(bytes_per_second: u64) -> Self {
        Self {
            limit: Some(ReadLimit {
                per_second: bytes_per_second,
                started: Instant::now(),
            }),
            ..Self::default()
        }
    }

    /// Files opened and read so far: unchanged files aren't read at all.
    pub fn files_read(&self) -> u64 {
        self.files_read.load(Ordering::Relaxed)
    }

    pub fn bytes_read(&self) -> ByteSize {
        ByteSize::from_bytes(self.bytes_read.load(Ordering::Relaxed))
    }

    /// Selected paths that were gone by the time the backup got to them.
    pub fn vanished(&self) -> u64 {
        self.vanished.load(Ordering::Relaxed)
    }

    /// The file being read most recently.
    pub fn current(&self) -> String {
        self.current
            .lock()
            .map(|current| current.clone())
            .unwrap_or_default()
    }

    fn set_current(&self, path: &Path) {
        if let Ok(mut current) = self.current.lock() {
            *current = path.to_string_lossy().into_owned();
        }
    }
}

impl Repo {
    /// Backs up `request.paths` as a new snapshot of `request.plan`. The
    /// plan's latest snapshot from this host is the parent, so files that
    /// haven't changed aren't read again.
    pub fn backup(
        self,
        request: &BackupRequest,
        progress: &Arc<Progress>,
    ) -> Result<BackupSummary, RepoError> {
        self.backup_keeping(request, progress)
            .map(|(summary, _)| summary)
    }

    /// Like [`Repo::backup`], and gives the repository back, to list the
    /// new snapshot without opening it again.
    pub fn backup_keeping(
        self,
        request: &BackupRequest,
        progress: &Arc<Progress>,
    ) -> Result<(BackupSummary, Self), RepoError> {
        if request.roots.is_empty() {
            return Err(RepoError::NothingSelected);
        }
        let tag = format!("{PLAN_TAG}{}", request.plan);
        let mut options = SnapshotOptions::default()
            .add_tags(&tag)
            .map_err(|err| self.error(&err))?;
        if let Some(time) = request.time {
            options = options.time(Some(time_of(time)?));
        }
        options.host.clone_from(&request.host);
        let snapshot = options.to_snapshot().map_err(|err| self.error(&err))?;
        let parents = ParentOptions::default().group_by(Some(
            SnapshotGroupCriterion::new().hostname(true).tags(true),
        ));
        let source = Source {
            paths: ordered(&request.paths),
            progress: progress.clone(),
        };
        let roots: Vec<PathBuf> = request.roots.iter().map(PathBuf::from).collect();
        let location = self.location().to_owned();
        let rustic = |err: Box<RusticError>| RepoError::Rustic {
            location: location.clone(),
            message: err.display_log(),
        };
        let repo = self.into_rustic().to_indexed_ids().map_err(&rustic)?;
        let snapshot = repo
            .archive(
                &BackupOptions::default().parent_opts(parents),
                &source,
                snapshot,
                &roots,
            )
            .map_err(&rustic)?;
        let repo = Self::new(location.clone(), repo.drop_index());

        let summary = snapshot.summary.unwrap_or_default();
        let vanished = progress.vanished();
        let summary = BackupSummary {
            snapshot: snapshot.id.to_string(),
            parent: snapshot.parent.map(|id| id.to_string()),
            host: snapshot.hostname,
            paths: snapshot.paths.iter().cloned().collect(),
            files_new: summary.files_new,
            files_changed: summary.files_changed,
            files_unmodified: summary.files_unmodified,
            dirs: summary.total_dirs_processed,
            files_read: progress.files_read(),
            bytes_read: progress.bytes_read(),
            data_added: ByteSize::from_bytes(summary.data_added),
            vanished,
            // Files that vanished between being listed and opened are among
            // rustic's errors too.
            errors: summary
                .error_count
                .saturating_sub(progress.vanished_at_open.load(Ordering::Relaxed)),
        };
        Ok((summary, repo))
    }
}

pub(crate) fn time_of(time: UnixTime) -> Result<rustic_core::jiff::Zoned, RepoError> {
    rustic_core::jiff::Timestamp::from_second(time.as_secs())
        .map(|ts| ts.to_zoned(rustic_core::jiff::tz::TimeZone::UTC))
        .map_err(|err| RepoError::InvalidTime(err.to_string()))
}

/// The selected paths and every folder above them, ordered as rustic builds
/// trees: each folder right before its contents. `Path`'s order compares
/// name by name, which is exactly that.
fn ordered(paths: &[String]) -> Vec<PathBuf> {
    let mut all = BTreeSet::new();
    for path in paths {
        let path = PathBuf::from(path);
        // The root folder itself isn't an entry: rustic's trees start below.
        for ancestor in path.ancestors().filter(|a| a.parent().is_some()) {
            if !all.insert(ancestor.to_path_buf()) {
                break;
            }
        }
    }
    all.into_iter().collect()
}

struct Source {
    paths: Vec<PathBuf>,
    progress: Arc<Progress>,
}

impl ReadSource for Source {
    type Open = OpenFile;
    type Iter = Box<dyn Iterator<Item = RusticResult<ReadSourceEntry<OpenFile>>> + Send>;

    fn size(&self) -> RusticResult<Option<u64>> {
        Ok(None)
    }

    fn entries(&self) -> Self::Iter {
        let mut wanted: HashMap<PathBuf, HashSet<OsString>> = HashMap::new();
        for path in &self.paths {
            if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
                wanted
                    .entry(parent.to_path_buf())
                    .or_default()
                    .insert(name.to_owned());
            }
        }
        Box::new(Entries {
            paths: self.paths.clone().into_iter(),
            folders: wanted.keys().cloned().collect(),
            wanted,
            listed: HashMap::new(),
            progress: self.progress.clone(),
        })
    }
}

/// Reads each path's metadata the way rustic's own walk does, right before
/// rustic needs it, so it matches what is read.
///
/// rustic maps a path from the entry its walk found it through, and a walk
/// follows a symlink it starts at. So each folder is listed once, and its
/// selected children mapped from that listing: symlinks stay symlinks.
struct Entries {
    paths: std::vec::IntoIter<PathBuf>,
    /// The selected names in each folder.
    wanted: HashMap<PathBuf, HashSet<OsString>>,
    /// Folders listed and not yet done with, and their selected entries.
    listed: HashMap<PathBuf, Result<HashMap<OsString, ignore::DirEntry>, String>>,
    /// Paths with entries below them.
    folders: HashSet<PathBuf>,
    progress: Arc<Progress>,
}

impl Iterator for Entries {
    type Item = RusticResult<ReadSourceEntry<OpenFile>>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let path = self.paths.next()?;
            let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                continue;
            };
            if !self.listed.contains_key(parent) {
                let wanted = self.wanted.remove(parent).unwrap_or_default();
                self.listed
                    .insert(parent.to_path_buf(), list(parent, &wanted));
            }
            let found = match self.listed.get_mut(parent) {
                Some(Ok(entries)) => entries.remove(name).ok_or(None),
                Some(Err(problem)) => Err(Some(problem.clone())),
                None => Err(None),
            };
            match found {
                Ok(found) => return Some(self.map_entry(&path, found)),
                // Gone since the walk, or its folder is.
                Err(None) => {
                    self.progress.vanished.fetch_add(1, Ordering::Relaxed);
                }
                Err(Some(problem)) => {
                    return Some(Err(source_error(&path, io::Error::other(problem))));
                }
            }
        }
    }
}

impl Entries {
    fn map_entry(
        &self,
        path: &Path,
        found: ignore::DirEntry,
    ) -> RusticResult<ReadSourceEntry<OpenFile>> {
        let mut entry = LocalSourceSaveOptions::default()
            .map_entry(found)
            .map_err(|err| source_error(path, err))?;
        // A symlink with entries below it is one the roots are reached
        // through (macOS's /var leads to /private/var): it's recorded as the
        // folder it leads to, the way a walk that starts there sees it.
        if !entry.node.is_dir() && self.folders.contains(path) {
            let real = std::fs::canonicalize(path).map_err(|err| source_error(path, err))?;
            let followed = ignore::WalkBuilder::new(real)
                .standard_filters(false)
                .max_depth(Some(0))
                .build()
                .next();
            if let Some(Ok(followed)) = followed {
                let followed = LocalSourceSaveOptions::default()
                    .map_entry(followed)
                    .map_err(|err| source_error(path, err))?;
                // Under its own name, not its target's.
                entry.node = Node::new_node(
                    path.file_name().unwrap_or_default(),
                    followed.node.node_type,
                    followed.node.meta,
                );
            }
        }
        // Folders are listed by their real path, but the snapshot keeps the
        // path the plan names.
        let open = entry.node.is_file().then(|| OpenFile {
            path: path.to_path_buf(),
            progress: self.progress.clone(),
        });
        Ok(ReadSourceEntry {
            path: path.to_path_buf(),
            node: entry.node,
            open,
        })
    }
}

/// The entries of `dir` named in `wanted`. A folder that is gone has none.
fn list(
    dir: &Path,
    wanted: &HashSet<OsString>,
) -> Result<HashMap<OsString, ignore::DirEntry>, String> {
    let mut found = HashMap::new();
    // A walk doesn't look inside a symlink it starts at, and folders above
    // the roots can be symlinks (macOS's /var).
    let real = match std::fs::canonicalize(dir) {
        Ok(real) => real,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(found),
        Err(err) => return Err(err.to_string()),
    };
    let walk = ignore::WalkBuilder::new(real)
        .standard_filters(false)
        .follow_links(false)
        .max_depth(Some(1))
        .build();
    for entry in walk {
        match entry {
            Ok(entry) if entry.depth() == 1 => {
                if wanted.contains(entry.file_name()) {
                    found.insert(entry.file_name().to_owned(), entry);
                }
            }
            Ok(_) => {}
            Err(err)
                if err
                    .io_error()
                    .is_some_and(|io| io.kind() == io::ErrorKind::NotFound) => {}
            Err(err) => return Err(err.to_string()),
        }
    }
    Ok(found)
}

fn source_error(
    path: &Path,
    err: impl std::error::Error + Send + Sync + 'static,
) -> Box<RusticError> {
    RusticError::with_source(ErrorKind::InputOutput, "Can't read `{path}`.", err)
        .attach_context("path", path.display().to_string())
}

struct OpenFile {
    path: PathBuf,
    progress: Arc<Progress>,
}

impl ReadSourceOpen for OpenFile {
    type Reader = Counted;

    fn open(self) -> RusticResult<Counted> {
        self.progress.set_current(&self.path);
        match File::open(&self.path) {
            Ok(file) => {
                self.progress.files_read.fetch_add(1, Ordering::Relaxed);
                Ok(Counted {
                    file,
                    progress: self.progress,
                })
            }
            Err(err) => {
                if err.kind() == io::ErrorKind::NotFound {
                    self.progress.vanished.fetch_add(1, Ordering::Relaxed);
                    self.progress
                        .vanished_at_open
                        .fetch_add(1, Ordering::Relaxed);
                }
                Err(source_error(&self.path, err))
            }
        }
    }
}

struct Counted {
    file: File,
    progress: Arc<Progress>,
}

impl Read for Counted {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.file.read(buf)?;
        let total = self
            .progress
            .bytes_read
            .fetch_add(read as u64, Ordering::Relaxed)
            + read as u64;
        if let Some(limit) = &self.progress.limit {
            limit.wait_for(total);
        }
        Ok(read)
    }
}

// Not on Windows yet: the walk hands over `/`-separated paths, and
// converting Windows paths comes with M12 (ADR 0007).
#[cfg(all(test, not(windows)))]
mod tests {
    use std::fs;

    use rustic_core::LsOptions;

    use super::*;
    use crate::{Destination, LocalStorage};

    const PASSWORD: &str = "pw";

    struct Setup {
        _dir: tempfile::TempDir,
        src: String,
        dest: Destination,
    }

    fn setup() -> Setup {
        let dir = tempfile::tempdir().unwrap();
        // Reached through a symlink, as macOS's temporary folders are.
        fs::create_dir(dir.path().join("real")).unwrap();
        std::os::unix::fs::symlink("real", dir.path().join("via")).unwrap();
        let src = dir.path().join("via/home");
        for file in [
            "docs/a.txt",
            "docs/[draft] *final*?.txt",
            "docs/skip.tmp",
            "build/out.o",
            "build/KEEP.md",
        ] {
            let path = src.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, format!("contents of {file}")).unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink("a.txt", src.join("docs/link")).unwrap();
        let dest = Destination::new(Arc::new(LocalStorage::new(dir.path().join("dest"))));
        dest.init(PASSWORD, None).unwrap();
        Setup {
            src: src.to_str().unwrap().to_owned(),
            _dir: dir,
            dest,
        }
    }

    impl Setup {
        fn request(&self, relative: &[&str]) -> BackupRequest {
            BackupRequest {
                plan: PlanId::new("docs").unwrap(),
                roots: vec![self.src.clone()],
                paths: relative
                    .iter()
                    .map(|p| format!("{}/{p}", self.src))
                    .collect(),
                time: None,
                host: None,
            }
        }

        fn backup(&self, relative: &[&str]) -> (BackupSummary, Arc<Progress>) {
            let progress = Arc::new(Progress::default());
            let repo = self.dest.open(PASSWORD).unwrap();
            let summary = repo.backup(&self.request(relative), &progress).unwrap();
            (summary, progress)
        }

        /// Every path in the latest snapshot, below the source folder.
        fn latest(&self) -> Vec<String> {
            let repo = self
                .dest
                .open(PASSWORD)
                .unwrap()
                .into_rustic()
                .to_indexed()
                .unwrap();
            let snap = repo.get_snapshot_from_str("latest", |_| true).unwrap();
            let root = repo.node_from_snapshot_and_path(&snap, &self.src).unwrap();
            let mut paths: Vec<String> = repo
                .ls(&root, &LsOptions::default().recursive(true))
                .unwrap()
                .map(|item| item.unwrap().0.to_string_lossy().into_owned())
                .collect();
            paths.sort();
            paths
        }
    }

    #[test]
    fn a_limit_slows_reading_down() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f");
        fs::write(&path, vec![7_u8; 30_000]).unwrap();
        let progress = Arc::new(Progress::limited(100_000));
        let mut reader = OpenFile {
            path,
            progress: Arc::clone(&progress),
        }
        .open()
        .unwrap();
        let mut read = Vec::new();
        reader.read_to_end(&mut read).unwrap();
        assert_eq!(read.len(), 30_000);
        assert_eq!(progress.bytes_read().as_bytes(), 30_000);
        assert!(progress.limit.as_ref().unwrap().started.elapsed() >= Duration::from_millis(290));
    }

    #[test]
    fn a_snapshot_holds_exactly_the_selected_paths() {
        let setup = setup();
        // build/ is left out but its KEEP.md is back in; docs/skip.tmp is out.
        let mut selected = vec![
            "docs",
            "docs/a.txt",
            "docs/[draft] *final*?.txt",
            "build/KEEP.md",
        ];
        if cfg!(unix) {
            selected.push("docs/link");
        }
        let (summary, progress) = setup.backup(&selected);
        assert_eq!(summary.files_new, selected.len() as u64 - 1);
        assert_eq!(summary.parent, None);
        assert_eq!(summary.paths, std::slice::from_ref(&setup.src));
        assert_eq!((summary.vanished, summary.errors), (0, 0));
        // The symlink isn't read; regular files are.
        assert_eq!(progress.files_read(), 3);

        let mut expected = vec![
            "build",
            "build/KEEP.md",
            "docs",
            "docs/[draft] *final*?.txt",
            "docs/a.txt",
        ];
        if cfg!(unix) {
            expected.push("docs/link");
        }
        assert_eq!(setup.latest(), expected);
    }

    #[test]
    fn unchanged_files_are_not_read_again() {
        let setup = setup();
        let selected = ["docs/a.txt", "docs/[draft] *final*?.txt", "build/KEEP.md"];
        let (first, _) = setup.backup(&selected);

        // A different size, so the change shows even within one second.
        fs::write(format!("{}/docs/a.txt", setup.src), "changed, and longer").unwrap();
        let (second, progress) = setup.backup(&selected);
        assert_eq!(second.parent.as_deref(), Some(first.snapshot.as_str()));
        assert_eq!((second.files_changed, second.files_unmodified), (1, 2));
        assert_eq!(progress.files_read(), 1);
        assert_eq!(progress.current(), format!("{}/docs/a.txt", setup.src));
    }

    #[test]
    fn files_gone_since_the_walk_are_skipped_and_counted() {
        let setup = setup();
        fs::remove_file(format!("{}/docs/a.txt", setup.src)).unwrap();
        let (summary, _) = setup.backup(&["docs/a.txt", "build/KEEP.md"]);
        assert_eq!((summary.vanished, summary.errors), (1, 0));
        assert_eq!(setup.latest(), ["build", "build/KEEP.md", "docs"]);
    }

    #[test]
    fn the_new_snapshot_lists_its_paths_kinds_and_contents() {
        let setup = setup();
        let mut request = setup.request(&["docs/a.txt", "build/KEEP.md"]);
        request.host = Some("laptop".to_owned());
        let repo = setup.dest.open(PASSWORD).unwrap();
        let (summary, repo) = repo
            .backup_keeping(&request, &Arc::new(Progress::default()))
            .unwrap();
        assert_eq!(summary.host, "laptop");
        let listed = repo.listing(&summary.snapshot).unwrap();

        let src = std::path::Path::new(&setup.src);
        // Every folder from the root down is in the snapshot.
        let folders: Vec<&str> = listed
            .iter()
            .filter(|l| l.kind == sietch_catalog::FileKind::Dir)
            .map(|l| l.path.as_str())
            .collect();
        assert!(
            src.ancestors()
                .filter(|a| a.parent().is_some())
                .all(|a| folders.contains(&a.to_str().unwrap())),
            "{folders:?}"
        );

        let a = listed
            .iter()
            .find(|l| l.path == format!("{}/docs/a.txt", setup.src))
            .unwrap();
        assert_eq!(a.kind, sietch_catalog::FileKind::File);
        assert_eq!(a.size, "contents of docs/a.txt".len() as u64);
        assert!(a.mtime.is_some());
        let keep = listed
            .iter()
            .find(|l| l.path == format!("{}/build/KEEP.md", setup.src))
            .unwrap();
        assert_ne!(a.content, keep.content);
        assert!(a.content.is_some());

        // The same contents give the same hash in the next snapshot.
        let repo = setup.dest.open(PASSWORD).unwrap();
        let (summary, repo) = repo
            .backup_keeping(&request, &Arc::new(Progress::default()))
            .unwrap();
        // Folders above the source, like `/tmp`, change as other tests run.
        let below = |listed: Vec<sietch_catalog::Listed>| -> Vec<_> {
            listed
                .into_iter()
                .filter(|l| l.path.starts_with(&setup.src))
                .collect()
        };
        let again = repo.listing(&summary.snapshot).unwrap();
        assert_eq!(below(again), below(listed));

        // A repository's key is the same however it's opened.
        let key = setup.dest.open(PASSWORD).unwrap().master_key();
        assert_eq!(key.len(), 64);
        assert_eq!(setup.dest.open(PASSWORD).unwrap().master_key(), key);
    }

    #[test]
    fn folders_come_before_their_contents() {
        let ordered = ordered(&["/h/a/b.txt".into(), "/h/a-z".into(), "/h/a".into()]);
        assert_eq!(
            ordered,
            ["/h", "/h/a", "/h/a/b.txt", "/h/a-z"].map(PathBuf::from)
        );
    }
}
