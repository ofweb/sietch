//! `dump`: one file as it was, or a folder as a zip or tar, written to any
//! writer as it's read, so the daemon can stream it to a browser without
//! staging it on disk.

use std::io::{self, BufReader, Read, Write};
use std::path::Path;

use rustic_core::repofile::{Node, NodeType};
use rustic_core::vfs::OpenFile;
use rustic_core::{IndexedFullStatus, LsOptions, Repository};
use sietch_proto::DumpFormat;
use sietch_types::ByteSize;
use zip::write::SimpleFileOptions;

use crate::repo::{Repo, RepoError};

/// Reads are this big, whatever the archive asks for.
const READ_SIZE: usize = 1 << 20;

/// A path found in a snapshot, ready to be written out.
pub struct Dumping {
    repo: Repository<IndexedFullStatus>,
    location: String,
    snapshot: String,
    path: String,
    node: Node,
    format: DumpFormat,
}

/// What a dump wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dumped {
    pub snapshot: String,
    pub format: DumpFormat,
    pub files: u64,
    pub size: ByteSize,
}

impl Repo {
    /// Finds `path` in the snapshot `which` (an id, a unique id prefix, or
    /// `latest`) and settles the format: [`DumpFormat::Auto`] is a file as it
    /// is, or a folder as a zip.
    pub fn dumping(
        self,
        which: &str,
        path: &str,
        format: DumpFormat,
    ) -> Result<Dumping, RepoError> {
        let snap = self
            .rustic_ref()
            .get_snapshot_from_str(which, |_| true)
            .map_err(|_| RepoError::NoSnapshot(which.to_owned()))?;
        let location = self.location().to_owned();
        let repo = self
            .into_rustic()
            .to_indexed()
            .map_err(|err| RepoError::Rustic {
                location: location.clone(),
                message: err.display_log(),
            })?;
        let node = repo
            .node_from_snapshot_and_path(&snap, path)
            .map_err(|_| RepoError::NotInSnapshot(path.to_owned()))?;
        let format = match (format, node.is_dir()) {
            (DumpFormat::Auto, true) => DumpFormat::Zip,
            (DumpFormat::Auto, false) => DumpFormat::Raw,
            (DumpFormat::Raw, true) => return Err(RepoError::FolderAsRaw(path.to_owned())),
            (format, _) => format,
        };
        Ok(Dumping {
            repo,
            location,
            snapshot: snap.id.to_string(),
            path: path.to_owned(),
            node,
            format,
        })
    }
}

impl Dumping {
    /// Inspect the same node that will be streamed, including its chunk identity.
    pub fn entry(&self) -> sietch_catalog::Listed {
        crate::listing::listed_of(Path::new(&self.path), &self.node)
    }

    pub const fn format(&self) -> DumpFormat {
        self.format
    }

    /// A name for what's written: the path's last part, with `.zip` or
    /// `.tar` for an archive.
    pub fn file_name(&self) -> String {
        let base = self.base().unwrap_or("snapshot");
        match self.format {
            DumpFormat::Zip => format!("{base}.zip"),
            DumpFormat::Tar => format!("{base}.tar"),
            DumpFormat::Auto | DumpFormat::Raw => base.to_owned(),
        }
    }

    fn base(&self) -> Option<&str> {
        Path::new(&self.path).file_name().and_then(|n| n.to_str())
    }

    /// Writes the file, or the archive, to `out`.
    pub fn write_to(self, out: impl Write) -> Result<Dumped, RepoError> {
        let failed = |err: Box<rustic_core::RusticError>| RepoError::Rustic {
            location: self.location.clone(),
            message: err.display_log(),
        };
        // Inside an archive, everything sits below the path's last part,
        // as `zip -r Documents.zip Documents` would have it.
        let mut entries = Vec::new();
        let base = self.base().map(str::to_owned);
        if self.node.is_dir() {
            if let Some(base) = &base {
                entries.push((base.clone(), self.node.clone()));
            }
            let listed = self
                .repo
                .ls(&self.node, &LsOptions::default().recursive(true))
                .map_err(failed)?;
            for entry in listed {
                let (relative, node) = entry.map_err(failed)?;
                let relative = relative
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                let name = match &base {
                    Some(base) => format!("{base}/{relative}"),
                    None => relative,
                };
                entries.push((name, node));
            }
        } else {
            entries.push((base.unwrap_or_else(|| "file".to_owned()), self.node.clone()));
        }

        let mut files = 0_u64;
        let mut size = 0_u64;
        let mut count = |node: &Node| {
            files += 1;
            size += node.meta.size;
        };
        let output = |err: io::Error| RepoError::Output(err.to_string());
        match self.format {
            DumpFormat::Auto | DumpFormat::Raw => {
                let mut out = out;
                io::copy(&mut self.reader(&self.node).map_err(failed)?, &mut out)
                    .map_err(output)?;
                out.flush().map_err(output)?;
                count(&self.node);
            }
            DumpFormat::Zip => {
                let mut zip = zip::ZipWriter::new_stream(out);
                for (name, node) in &entries {
                    let options = SimpleFileOptions::default()
                        .compression_method(zip::CompressionMethod::Deflated)
                        .last_modified_time(zip_time(node))
                        .unix_permissions(node.meta.mode.unwrap_or(0o644) & 0o777)
                        .large_file(node.meta.size >= u64::from(u32::MAX));
                    let zipped = |err: zip::result::ZipError| RepoError::Output(err.to_string());
                    match &node.node_type {
                        NodeType::Dir => {
                            zip.add_directory(name.as_str(), options).map_err(zipped)?
                        }
                        NodeType::File => {
                            zip.start_file(name.as_str(), options).map_err(zipped)?;
                            io::copy(&mut self.reader(node).map_err(failed)?, &mut zip)
                                .map_err(output)?;
                            count(node);
                        }
                        link @ NodeType::Symlink { .. } => zip
                            .add_symlink(name.as_str(), link.to_link().to_string_lossy(), options)
                            .map_err(zipped)?,
                        // Devices, pipes and sockets have nothing to read.
                        _ => {}
                    }
                }
                let mut out = zip
                    .finish()
                    .map_err(|err| RepoError::Output(err.to_string()))?;
                out.flush().map_err(output)?;
            }
            DumpFormat::Tar => {
                let mut tar = tar::Builder::new(out);
                for (name, node) in &entries {
                    let mut header = tar::Header::new_gnu();
                    header.set_mode(node.meta.mode.unwrap_or(0o644) & 0o7777);
                    header.set_mtime(
                        node.meta
                            .mtime
                            .map_or(0, |t| u64::try_from(t.as_second()).unwrap_or(0)),
                    );
                    match &node.node_type {
                        NodeType::Dir => {
                            header.set_entry_type(tar::EntryType::Directory);
                            header.set_size(0);
                            tar.append_data(&mut header, format!("{name}/"), io::empty())
                                .map_err(output)?;
                        }
                        NodeType::File => {
                            header.set_entry_type(tar::EntryType::Regular);
                            header.set_size(node.meta.size);
                            let reader = self.reader(node).map_err(failed)?;
                            tar.append_data(&mut header, name, reader).map_err(output)?;
                            count(node);
                        }
                        link @ NodeType::Symlink { .. } => {
                            header.set_entry_type(tar::EntryType::Symlink);
                            header.set_size(0);
                            tar.append_link(&mut header, name, link.to_link())
                                .map_err(output)?;
                        }
                        _ => {}
                    }
                }
                let mut out = tar.into_inner().map_err(output)?;
                out.flush().map_err(output)?;
            }
        }
        Ok(Dumped {
            snapshot: self.snapshot,
            format: self.format,
            files,
            size: ByteSize::from_bytes(size),
        })
    }

    fn reader(&self, node: &Node) -> rustic_core::RusticResult<BufReader<FileReader<'_>>> {
        let file = self.repo.open_file(node)?;
        let size = usize::try_from(node.meta.size).unwrap_or(usize::MAX);
        Ok(BufReader::with_capacity(
            READ_SIZE,
            FileReader {
                repo: &self.repo,
                file,
                offset: 0,
                size,
            },
        ))
    }
}

/// A file in the repository, read in order.
struct FileReader<'a> {
    repo: &'a Repository<IndexedFullStatus>,
    file: OpenFile,
    offset: usize,
    size: usize,
}

impl Read for FileReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.size - self.offset;
        if left == 0 || buf.is_empty() {
            return Ok(0);
        }
        let want = buf.len().min(left);
        let bytes = self
            .repo
            .read_file_at(&self.file, self.offset, want)
            .map_err(|err| io::Error::other(err.display_log()))?;
        let n = bytes.len().min(want);
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the file ends before its size",
            ));
        }
        buf[..n].copy_from_slice(&bytes[..n]);
        self.offset += n;
        Ok(n)
    }
}

/// Zip keeps local times from 1980 to 2107; the time is taken as UTC, and
/// outside that range it's left out.
fn zip_time(node: &Node) -> zip::DateTime {
    node.meta
        .mtime
        .map(|t| t.to_zoned(jiff::tz::TimeZone::UTC).datetime())
        .and_then(|t| {
            zip::DateTime::from_date_and_time(
                u16::try_from(t.year()).ok()?,
                u8::try_from(t.month()).ok()?,
                u8::try_from(t.day()).ok()?,
                u8::try_from(t.hour()).ok()?,
                u8::try_from(t.minute()).ok()?,
                u8::try_from(t.second()).ok()?,
            )
            .ok()
        })
        .unwrap_or_default()
}

// Not on Windows yet: backups take `/`-separated paths until M13 (ADR 0007).
#[cfg(all(test, not(windows)))]
mod tests {
    use std::io::Cursor;
    use std::{fs, sync::Arc};

    use sietch_types::{PlanId, UnixTime};

    use super::*;
    use crate::{BackupRequest, Destination, LocalStorage, Progress};

    #[test]
    fn a_file_as_it_is_and_a_folder_as_a_zip_or_tar() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("home/Documents");
        fs::create_dir_all(src.join("taxes")).unwrap();
        fs::write(src.join("notes.txt"), "remember the milk").unwrap();
        // Bigger than a read, in several chunks.
        let noise: Vec<u8> = (0..3_000_000u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 11) as u8)
            .collect();
        fs::write(src.join("taxes/scan.pdf"), &noise).unwrap();
        std::os::unix::fs::symlink("../notes.txt", src.join("taxes/link")).unwrap();
        let dest = Destination::new(Arc::new(LocalStorage::new(dir.path().join("dest"))));
        let src_str = src.to_str().unwrap().to_owned();
        let request = BackupRequest {
            plan: PlanId::new("docs").unwrap(),
            roots: vec![src_str.clone()],
            paths: ["notes.txt", "taxes", "taxes/scan.pdf", "taxes/link"]
                .iter()
                .map(|p| format!("{src_str}/{p}"))
                .collect(),
            time: Some(UnixTime::from_secs(1_700_000_000)),
            host: None,
        };
        dest.init("pw", None)
            .unwrap()
            .backup(&request, &Arc::new(Progress::default()))
            .unwrap();
        let dumping = |path: &str, format| dest.open("pw").unwrap().dumping("latest", path, format);

        // A file, as it is.
        let scan = format!("{src_str}/taxes/scan.pdf");
        let file = dumping(&scan, DumpFormat::Auto).unwrap();
        assert_eq!(file.format(), DumpFormat::Raw);
        assert_eq!(file.file_name(), "scan.pdf");
        let mut out = Vec::new();
        let dumped = file.write_to(&mut out).unwrap();
        assert_eq!(out, noise);
        assert_eq!((dumped.files, dumped.size.as_bytes()), (1, 3_000_000));

        // A folder can't be one file.
        let err = dumping(&src_str, DumpFormat::Raw).err().unwrap();
        assert!(matches!(err, RepoError::FolderAsRaw(_)), "{err}");
        let err = dumping(&format!("{src_str}/nope"), DumpFormat::Auto)
            .err()
            .unwrap();
        assert!(matches!(err, RepoError::NotInSnapshot(_)), "{err}");

        // A folder, as a zip.
        let folder = dumping(&src_str, DumpFormat::Auto).unwrap();
        assert_eq!(folder.format(), DumpFormat::Zip);
        assert_eq!(folder.file_name(), "Documents.zip");
        let mut out = Vec::new();
        let dumped = folder.write_to(&mut out).unwrap();
        assert_eq!(dumped.files, 2);
        let mut zip = zip::ZipArchive::new(Cursor::new(out)).unwrap();
        let mut names: Vec<String> = zip
            .file_names()
            .map(|name| name.unwrap().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "Documents/",
                "Documents/notes.txt",
                "Documents/taxes/",
                "Documents/taxes/link",
                "Documents/taxes/scan.pdf",
            ]
        );
        let mut read = |name: &str| {
            let mut contents = Vec::new();
            zip.by_name(name)
                .unwrap()
                .read_to_end(&mut contents)
                .unwrap();
            contents
        };
        assert_eq!(read("Documents/taxes/scan.pdf"), noise);
        assert_eq!(read("Documents/notes.txt"), b"remember the milk");

        // And as a tar.
        let mut out = Vec::new();
        dumping(&src_str, DumpFormat::Tar)
            .unwrap()
            .write_to(&mut out)
            .unwrap();
        let mut tar = tar::Archive::new(Cursor::new(out));
        let mut found = Vec::new();
        for entry in tar.entries().unwrap() {
            let mut entry = entry.unwrap();
            let name = entry.path().unwrap().to_string_lossy().into_owned();
            let mut contents = Vec::new();
            entry.read_to_end(&mut contents).unwrap();
            let link = entry
                .link_name()
                .unwrap()
                .map(|l| l.to_string_lossy().into_owned());
            found.push((name, contents.len(), link));
        }
        found.sort();
        assert_eq!(
            found,
            [
                ("Documents/".to_owned(), 0, None),
                ("Documents/notes.txt".to_owned(), 17, None),
                ("Documents/taxes/".to_owned(), 0, None),
                (
                    "Documents/taxes/link".to_owned(),
                    0,
                    Some("../notes.txt".to_owned())
                ),
                ("Documents/taxes/scan.pdf".to_owned(), 3_000_000, None),
            ]
        );
    }
}
