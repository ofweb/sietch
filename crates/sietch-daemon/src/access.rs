//! How this device opens repositories
//! ([ADR 0011](../../.workflow/decisions/adr/0011-devices-and-read-keys.md)).
//!
//! Each device's repository is the folder of a destination named after it.
//! This device opens its own with the password its config names, or else
//! the one it derives from its key; another device's with the read key
//! that device sealed for it in `sietch/<owner>/readers/<this>`.

use std::path::Path;

use sietch_catalog::DeviceKey;
use sietch_config::{Config, DestinationConfig, Storage};
use sietch_proto::Failure;
use sietch_repo::{Destination, Repo};
use sietch_secrets::{Resolver, Secret};
use sietch_types::{DestinationId, DeviceId, SecretRef};

/// What opening a repository takes.
#[derive(Clone, Copy)]
pub struct Access<'a> {
    pub device: &'a DeviceId,
    pub key: &'a DeviceKey,
    pub secrets: &'a Resolver,
    pub home: &'a str,
    pub data_dir: &'a Path,
    pub config: &'a Config,
}

/// Reads a secret a destination's storage takes, such as a Drive sign-in.
pub type SecretLookup<'a> = &'a dyn Fn(&SecretRef) -> Result<sietch_secrets::SecretString, String>;

/// Reads secrets through the daemon's resolver.
pub fn resolving(
    secrets: &Resolver,
) -> impl Fn(&SecretRef) -> Result<sietch_secrets::SecretString, String> + '_ {
    |reference| {
        secrets
            .resolve(reference)
            .map(|secret| secret.to_secret_string())
            .map_err(|err| crate::failure(format!("can't read `{reference}`"), &err).one_line())
    }
}

/// A destination, with every device's repository and records in it.
pub fn place(
    id: &DestinationId,
    dest: &DestinationConfig,
    config: &Config,
    home: &str,
    data_dir: &Path,
    secret: SecretLookup<'_>,
) -> Result<Destination, Failure> {
    crate::volume::require(dest.volume.as_ref())?;
    let storage = dest
        .storage(home)
        .map_err(|problem| Failure::new(format!("destination `{id}`: {problem}")))?;
    if let (Storage::Local { path }, Some(volume)) = (&storage, &dest.volume) {
        let (handle, root) =
            sietch_os::pin_volume(&volume.mount, &volume.uuid, path).map_err(|err| {
                crate::failure(format!("Cannot open removable destination {id}"), &err)
            })?;
        return Ok(Destination::new(std::sync::Arc::new(
            sietch_repo::LocalStorage::pinned(root, handle, path.clone()),
        )));
    }
    match &storage {
        Storage::Local { .. } => Destination::from_config(&storage, secret)
            .map_err(|problem| Failure::new(format!("destination `{id}`: {problem}"))),
        Storage::Gdrive(_) => {
            crate::plugins_ops::ensure_shipped_enabled(config, "gdrive")?;
            Destination::from_config(&storage, secret)
                .map_err(|problem| Failure::new(format!("destination `{id}`: {problem}")))
        }
        Storage::B2(_) | Storage::Plugin(_) => {
            crate::plugins_ops::open_wasm_storage(id, config, dest, data_dir, &storage, secret)
        }
    }
}

/// `owner`'s repository in a destination.
pub fn repository(
    id: &DestinationId,
    place: &Destination,
    owner: &DeviceId,
) -> Result<Destination, Failure> {
    place
        .device(owner)
        .map_err(|err| crate::failure(format!("destination `{id}`"), &err))
}

/// The password a device derives for its own repositories when its config
/// names none.
pub fn derived_password(key: &DeviceKey, device: &DeviceId) -> Secret {
    Secret::new(key.repository_password(device.as_str()))
}

/// The read key `owner` sealed in a destination for device `this`.
pub fn read_key(
    id: &DestinationId,
    place: &Destination,
    owner: &DeviceId,
    this: &DeviceId,
    key: &DeviceKey,
) -> Result<Secret, Failure> {
    let sealed = place.read_reader(owner, this).map_err(|err| {
        crate::failure(
            format!(
                "`{owner}` hasn't given this device a key to its repository in `{id}` (yet): \
                 it does once it has synced since pairing"
            ),
            &err,
        )
    })?;
    let context = sietch_catalog::read_key_context(owner.as_str(), this.as_str());
    let refused = || format!("the key `{owner}` left for this device in `{id}` doesn't open");
    let password = key
        .unseal(&sealed, &context)
        .map_err(|err| crate::failure(refused(), &err))?;
    String::from_utf8(password)
        .map(Secret::new)
        .map_err(|_| Failure::new(refused()))
}

/// What to say when `owner`'s repository in `id` doesn't open.
pub fn open_failed(id: &DestinationId, owner: &DeviceId, this: &DeviceId) -> String {
    if owner == this {
        format!("can't open destination `{id}`")
    } else {
        format!("can't open `{owner}`'s repository in `{id}`")
    }
}

impl Access<'_> {
    /// The password to this device's own repository in a destination.
    pub fn own_password(
        &self,
        id: &DestinationId,
        config: &DestinationConfig,
    ) -> Result<Secret, Failure> {
        match &config.password {
            Some(reference) => self
                .secrets
                .resolve(reference)
                .map_err(|err| crate::failure(format!("can't open destination `{id}`"), &err)),
            None => Ok(derived_password(self.key, self.device)),
        }
    }

    /// The password to `owner`'s repository: this device's own, or a read
    /// key.
    pub fn password(
        &self,
        id: &DestinationId,
        config: &DestinationConfig,
        place: &Destination,
        owner: &DeviceId,
    ) -> Result<Secret, Failure> {
        if owner == self.device {
            self.own_password(id, config)
        } else {
            read_key(id, place, owner, self.device, self.key)
        }
    }

    /// Opens `owner`'s repository in a destination: this device's if
    /// `owner` is `None`.
    pub fn open(
        &self,
        id: &DestinationId,
        config: &DestinationConfig,
        owner: Option<&DeviceId>,
    ) -> Result<Repo, Failure> {
        let owner = owner.unwrap_or(self.device);
        let place = place(
            id,
            config,
            self.config,
            self.home,
            self.data_dir,
            &resolving(self.secrets),
        )?;
        let password = self.password(id, config, &place, owner)?;
        repository(id, &place, owner)?
            .open(password.expose_secret())
            .map_err(|err| crate::failure(open_failed(id, owner, self.device), &err))
    }
}
