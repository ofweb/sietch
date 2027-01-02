//! Destinations and the restic repositories in them.

use std::sync::Arc;

use rustic_core::{
    ConfigOptions, Credentials, Id, KeyOptions, OpenStatus, Repository, RepositoryBackends,
    RepositoryOptions, RusticError, repofile::ConfigFile,
};

use sietch_types::SecretRef;

use crate::{
    DriveEndpoints, DriveSettings, DriveStorage, LocalStorage,
    backend::StorageBackend,
    storage::{Storage, StorageError, StoragePath},
};

/// A place backups go, reached through its storage plugin.
#[derive(Clone)]
pub struct Destination {
    storage: Arc<dyn Storage>,
}

/// Whether a destination can take backups yet.
#[derive(Debug)]
pub enum State {
    /// Not there right now: an unplugged disk, an unmounted share.
    Unreachable(StorageError),
    /// There, but without a repository: `sietch dest init` makes one.
    Empty,
    /// Holds a repository.
    Ready,
}

/// The chunker settings, which decide where files are cut into blobs.
/// Destinations of one setup share them, so the same file makes the same
/// blobs everywhere and copying between destinations doesn't grow (ADR 0005).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkerParams {
    pub polynomial: String,
    pub chunker: String,
    pub sizes: [Option<usize>; 3],
}

#[derive(Debug, thiserror::Error)]
pub enum RepoError {
    #[error("{location} already holds a repository")]
    AlreadyInitialised { location: String },
    #[error("{location} doesn't hold a repository yet")]
    NotInitialised { location: String },
    #[error("the password doesn't open the repository at {location}")]
    WrongPassword { location: String },
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("there's no snapshot `{0}`")]
    NoSnapshot(String),
    #[error("`{0}` isn't in the snapshot")]
    NotInSnapshot(String),
    #[error("{} isn't empty; restore into a new or empty folder", .0.display())]
    TargetNotEmpty(std::path::PathBuf),
    #[error("{} is already there; nothing was written over it", .0.display())]
    TargetExists(std::path::PathBuf),
    #[error("`{0}` is a folder: dump it as a zip or a tar")]
    FolderAsRaw(String),
    #[error("can't write what's dumped: {0}")]
    Output(String),
    #[error(
        "the retention keeps nothing; set at least one of last, hourly, daily, weekly, monthly or yearly above zero"
    )]
    KeepsNothing,
    #[error("nothing is selected to back up")]
    NothingSelected,
    #[error("`{0}` isn't a time a snapshot can have")]
    InvalidTime(String),
    #[error("the repository at {location}: {message}")]
    Rustic { location: String, message: String },
}

/// An open repository.
pub struct Repo {
    location: String,
    repo: Repository<OpenStatus>,
}

impl Destination {
    pub fn new(storage: Arc<dyn Storage>) -> Self {
        Self { storage }
    }

    /// The storage a destination's config describes, with `secret` reading
    /// the secrets it takes. Plugins other than the built-in ones come with
    /// the plugin host (ADR 0008).
    pub fn from_config(
        storage: &sietch_config::Storage,
        secret: &dyn Fn(&SecretRef) -> Result<secrecy::SecretString, String>,
    ) -> Result<Self, String> {
        Ok(match storage {
            sietch_config::Storage::Local { path } => Self::new(Arc::new(LocalStorage::new(path))),
            sietch_config::Storage::Gdrive(drive) => {
                let token = drive.token.as_ref().ok_or(
                    "this device hasn't signed in to Google Drive: `sietch dest sign-in` does, \
                     and prints the token to set as `token`",
                )?;
                Self::new(Arc::new(DriveStorage::new(DriveSettings {
                    folder: drive.folder.clone(),
                    client_id: drive.client_id.clone(),
                    client_secret: secret(&drive.client_secret)?,
                    refresh_token: secret(token)?,
                    endpoints: DriveEndpoints::from_env(),
                })))
            }
            sietch_config::Storage::B2(_) | sietch_config::Storage::Plugin(_) => {
                return Err(
                    "WASM storage plugins must be opened through `sietch-plugin-host`".to_owned(),
                );
            }
        })
    }

    pub fn location(&self) -> String {
        self.storage.location()
    }

    pub fn storage(&self) -> &Arc<dyn Storage> {
        &self.storage
    }

    /// Looks without a password: only whether the repository's `config`
    /// file is there.
    pub fn state(&self) -> State {
        if let Err(err) = self.storage.info() {
            return State::Unreachable(err);
        }
        let config = StoragePath::new("config").expect("a valid path");
        match self.storage.read(&config, Some(0..0)) {
            Ok(_) => State::Ready,
            Err(StorageError::NotFound(_)) => State::Empty,
            Err(err) => State::Unreachable(err),
        }
    }

    /// Creates a repository, with the same chunker settings as `like` if
    /// given, or new random ones.
    pub fn init(&self, password: &str, like: Option<&Repo>) -> Result<Repo, RepoError> {
        self.storage.create()?;
        match self.state() {
            State::Unreachable(err) => return Err(err.into()),
            State::Ready => {
                return Err(RepoError::AlreadyInitialised {
                    location: self.location(),
                });
            }
            State::Empty => {}
        }
        let credentials = Credentials::password(password);
        let repo = self.repository()?;
        let pack_size = self
            .storage
            .pack_size()
            .and_then(|size| u32::try_from(size).ok());
        let repo = match like {
            None => {
                let mut options = ConfigOptions::default();
                options.set_datapack_size =
                    pack_size.map(|size| bytesize::ByteSize::b(size.into()));
                repo.init(&credentials, &KeyOptions::default(), &options)
            }
            Some(like) => {
                let mut config: ConfigFile = like.repo.config().clone();
                // The same settings, but a repository of its own, with the
                // pack size this storage wants.
                config.id = Id::random().into();
                config.append_only = None;
                if pack_size.is_some() {
                    config.datapack_size = pack_size;
                }
                repo.init_with_config(&credentials, &KeyOptions::default(), config)
            }
        }
        .map_err(|err| self.rustic_error(&err))?;
        Ok(Repo {
            location: self.location(),
            repo,
        })
    }

    pub fn open(&self, password: &str) -> Result<Repo, RepoError> {
        match self.state() {
            State::Unreachable(err) => return Err(err.into()),
            State::Empty => {
                return Err(RepoError::NotInitialised {
                    location: self.location(),
                });
            }
            State::Ready => {}
        }
        let repo = self
            .repository()?
            .open(&Credentials::password(password))
            .map_err(|err| self.rustic_error(&err))?;
        Ok(Repo {
            location: self.location(),
            repo,
        })
    }

    fn repository(&self) -> Result<Repository<()>, RepoError> {
        let backends =
            RepositoryBackends::new(Arc::new(StorageBackend::new(self.storage.clone())), None);
        Repository::new(&RepositoryOptions::default(), &backends)
            .map_err(|err| self.rustic_error(&err))
    }

    fn rustic_error(&self, err: &RusticError) -> RepoError {
        let location = self.location();
        if err.is_incorrect_password() {
            RepoError::WrongPassword { location }
        } else {
            RepoError::Rustic {
                location,
                message: err.display_log(),
            }
        }
    }
}

impl Repo {
    pub(crate) const fn new(location: String, repo: Repository<OpenStatus>) -> Self {
        Self { location, repo }
    }

    pub(crate) fn rustic_ref(&self) -> &Repository<OpenStatus> {
        &self.repo
    }

    pub(crate) fn into_rustic(self) -> Repository<OpenStatus> {
        self.repo
    }

    pub(crate) fn error(&self, err: &RusticError) -> RepoError {
        RepoError::Rustic {
            location: self.location.clone(),
            message: err.display_log(),
        }
    }

    pub fn location(&self) -> &str {
        &self.location
    }

    /// The size data packs start at, when it isn't rustic's default.
    #[cfg(test)]
    pub(crate) fn datapack_size(&self) -> Option<u32> {
        self.repo.config().datapack_size
    }

    pub fn chunker_params(&self) -> ChunkerParams {
        let config = self.repo.config();
        ChunkerParams {
            polynomial: config.chunker_polynomial.clone(),
            chunker: config.chunker.unwrap_or_default().to_string(),
            sizes: [
                config.chunk_size,
                config.chunk_min_size,
                config.chunk_max_size,
            ],
        }
    }

    /// The repository format version: 2 has compression.
    pub fn version(&self) -> u32 {
        self.repo.config().version
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn destination(dir: &std::path::Path, name: &str) -> Destination {
        Destination::new(Arc::new(LocalStorage::new(dir.join(name))))
    }

    #[test]
    fn destinations_of_a_setup_share_chunker_params() {
        let dir = tempfile::tempdir().unwrap();
        let nas = destination(dir.path(), "nas");
        let usb = destination(dir.path(), "usb");
        // Not made yet, but on a disk that's there.
        assert!(matches!(nas.state(), State::Empty));

        let first = nas.init("nas password", None).unwrap();
        let second = usb.init("usb password", Some(&first)).unwrap();
        assert_eq!(first.version(), 2);
        assert_eq!(first.chunker_params(), second.chunker_params());
        assert_ne!(first.repo.config().id, second.repo.config().id);

        // And it holds when opened again.
        let reopened = usb.open("usb password").unwrap();
        assert_eq!(reopened.chunker_params(), first.chunker_params());

        let fresh = destination(dir.path(), "other").init("pw", None).unwrap();
        assert_ne!(fresh.chunker_params(), first.chunker_params());
    }

    #[test]
    fn a_repository_is_initialised_once() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("usb")).unwrap();
        let usb = destination(dir.path(), "usb");
        usb.init("pw", None).unwrap();
        assert!(matches!(usb.state(), State::Ready));
        let err = usb.init("pw", None).err().unwrap();
        assert!(matches!(err, RepoError::AlreadyInitialised { .. }), "{err}");
    }

    #[test]
    fn missing_folders_wrong_passwords_and_empty_destinations_are_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        // The folder is made, but not the disk it's on.
        let gone = destination(dir.path(), "unplugged/sietch");
        assert!(matches!(gone.state(), State::Unreachable(_)));
        assert!(matches!(gone.init("pw", None), Err(RepoError::Storage(_))));

        std::fs::create_dir(dir.path().join("usb")).unwrap();
        let usb = destination(dir.path(), "usb");
        assert!(matches!(
            usb.open("pw"),
            Err(RepoError::NotInitialised { .. })
        ));
        usb.init("right", None).unwrap();
        let err = usb.open("wrong").err().unwrap();
        assert!(matches!(err, RepoError::WrongPassword { .. }), "{err}");
    }
}
