//! Requests about pairing devices: inviting one, joining with an invite,
//! listing and removing them, and seeing another device's settings and
//! status ([ADR 0011](../../../.workflow/decisions/adr/0011-devices-and-read-keys.md)).

use std::collections::BTreeMap;

use sietch_catalog::{EncryptionKey, PublicKey, PublicKeys, Trusted};
use sietch_config::{Config, DestinationConfig, INVITE_VERSION, Invite};
use sietch_proto::{
    ConfigFileView, ConfigText, ConfigView, DeviceView, DevicesView, Failure, PlanView, Response,
    StatusView,
};
use sietch_types::{DestinationId, DeviceId, SecretRef};

use super::{Core, shared_failed};
use crate::host::Host;
use crate::runner::Runner;
use crate::{config, history, settings};

impl<H: Host, R: Runner> Core<H, R> {
    /// This device's key, or a failure that says why it can't be read.
    fn own_key(&self) -> Result<sietch_catalog::DeviceKey, Failure> {
        crate::device_key(&self.paths.config_dir)
    }

    /// Every device whose records count here.
    pub(super) fn trusted(&self) -> Result<BTreeMap<DeviceId, Trusted>, Failure> {
        let failed = |err: sietch_store::SharedError| shared_failed(&err);
        Ok(sietch_catalog::trust(
            self.shared.device(),
            self.own_key()?.public_keys(),
            &self.shared.pins().map_err(failed)?,
            &self.shared.peers().map_err(failed)?,
        ))
    }

    pub(super) fn invite(&mut self, device: &DeviceId) -> Result<Response, Failure> {
        let this = self.shared.device().clone();
        if !self.knows_own_records() {
            return Err(Failure::new(
                "this device hasn't read its own records yet; `sietch sync` reads them",
            ));
        }
        let loaded = self.loaded()?;
        if loaded.config.destination.is_empty() {
            return Err(Failure::new(
                "there are no destinations to share yet; `sietch dest add` adds one",
            ));
        }
        if device == &this {
            return Err(Failure::new(format!("`{device}` is this device")));
        }
        let keys = self.own_key()?.public_keys();
        let now = self.host.now();
        if self
            .trusted()?
            .get(device)
            .is_some_and(|trusted| trusted.until.is_none())
        {
            return Err(Failure::new(format!(
                "`{device}` is already paired with this device"
            )));
        }
        let mut secret = [0_u8; 32];
        getrandom::fill(&mut secret)
            .map_err(|err| Failure::new(format!("can't make the invite's secret: {err}")))?;
        self.shared
            .add_invite(device, &secret, now)
            .map_err(|e| shared_failed(&e))?;
        let mut destinations = loaded.config.destination.clone();
        for dest in destinations.values_mut() {
            // The new device has a repository and a password of its own.
            dest.password = None;
        }
        let invite = Invite {
            sietch_invite: INVITE_VERSION,
            device: device.clone(),
            from: this,
            from_signing_key: keys.signing.to_string(),
            from_encryption_key: keys.encryption.to_string(),
            secret: hex::encode(secret),
            destination: destinations,
        };
        // Publish this device's keys and records, so the new one finds them.
        self.start_records(Vec::new());
        Ok(Response::Invited {
            device: device.clone(),
            invite: invite.to_text(),
        })
    }

    pub(super) fn join(
        &mut self,
        text: &str,
        paths: &BTreeMap<DestinationId, String>,
        passwords: &BTreeMap<DestinationId, SecretRef>,
    ) -> Result<Response, Failure> {
        let invite = Invite::parse(text)
            .map_err(|problem| Failure::new(format!("that isn't a sietch invite: {problem}")))?;
        let damaged = || Failure::new("the invite is damaged: its keys don't read");
        let inviter = PublicKeys {
            signing: PublicKey::from_hex(&invite.from_signing_key).map_err(|_| damaged())?,
            encryption: EncryptionKey::from_hex(&invite.from_encryption_key)
                .map_err(|_| damaged())?,
        };
        let secret = hex::decode(&invite.secret)
            .ok()
            .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
            .ok_or_else(|| Failure::new("the invite's secret is damaged"))?;
        if invite.from == invite.device {
            return Err(Failure::new("the invite is for the device that made it"));
        }
        let destinations = destinations(invite.destination.clone(), paths, passwords)?;
        let file = self.write_joined_config(&invite.device, &destinations)?;
        // The config names the device now: its records are the invite's.
        self.refresh_config();
        let keys = self.own_key()?.public_keys();
        self.shared
            .pin(&invite.from, inviter)
            .map_err(|e| shared_failed(&e))?;
        self.shared
            .set_join_proof(Some(&sietch_catalog::join_proof(
                &secret,
                invite.device.as_str(),
                &keys,
            )))
            .map_err(|e| shared_failed(&e))?;
        self.start_records(Vec::new());
        Ok(Response::Joined {
            device: invite.device,
            inviter: invite.from,
            file,
        })
    }

    /// Names this device and adds the invite's destinations to
    /// `sietch.toml`, creating it if there's none yet.
    fn write_joined_config(
        &self,
        device: &DeviceId,
        destinations: &BTreeMap<DestinationId, DestinationConfig>,
    ) -> Result<String, Failure> {
        let (dir, home) = (&self.paths.config_dir, &self.paths.home);
        let main = dir.join("sietch.toml");
        let files = match config::read_sources(dir, home) {
            Ok(files) => files,
            Err(_) if !main.exists() => vec![(main.clone(), String::new())],
            Err(failure) => return Err(failure),
        };
        let new = sietch_config::join_config(&files[0].1, device, destinations)
            .map_err(|err| Failure::new(err.to_string()))?;
        config::load(dir, home, &files, Some((&main, &new))).map_err(|f| Failure {
            message: "joining would break the config, so nothing changed".to_owned(),
            causes: f.causes,
        })?;
        if !dir.exists() {
            std::fs::create_dir_all(dir)
                .map_err(|err| crate::failure("can't make the config folder", &err))?;
        }
        let file = config::name(dir, &main, home);
        crate::history::save(
            dir,
            home,
            vec![(file.clone(), Some(new))],
            format!("Joined as `{device}`"),
            self.host.now(),
        )?;
        Ok(file)
    }

    pub(super) fn devices(&self) -> Result<DevicesView, Failure> {
        let now = self.host.now();
        let this = self.shared.device().clone();
        let trusted = self.trusted()?;
        let peers = self.shared.peers().map_err(|e| shared_failed(&e))?;
        let statuses: BTreeMap<DeviceId, _> = self
            .shared
            .device_statuses()
            .map_err(|e| shared_failed(&e))?
            .into_iter()
            .map(|status| (status.device.clone(), status))
            .collect();
        let mut devices = Vec::new();
        for (device, trusted) in &trusted {
            let status = statuses.get(device);
            let removed_at = trusted.until.and_then(|_| {
                peers
                    .iter()
                    .filter(|peer| &peer.device == device)
                    .filter_map(|peer| peer.removed.map(|removed| removed.at))
                    .min()
            });
            let plans = self.device_plans(device)?;
            let seen_at = status.map(|status| status.seen_at);
            devices.push(DeviceView {
                device: device.clone(),
                via: (device != &this).then(|| trusted.via.clone()),
                this: device == &this,
                seen_at,
                sietch_version: status.map(|status| status.sietch_version.clone()),
                removed_at,
                removed_by: trusted.removed_by.clone(),
                stale: device != &this
                    && removed_at.is_none()
                    && seen_at.is_some_and(|seen| sietch_sched::device_is_stale(seen, now)),
                plans: count(plans.iter()),
                failing: count(plans.iter().filter(|plan| plan.failing)),
                stale_plans: count(plans.iter().filter(|plan| plan.stale)),
            });
        }
        Ok(DevicesView {
            now,
            devices,
            invited: self.shared.invited().map_err(|e| shared_failed(&e))?,
        })
    }

    /// Unpairs `device`, everywhere: every device that trusts this one
    /// stops counting its records and takes back the read keys it gave it.
    pub(super) fn remove_device(&mut self, device: &DeviceId) -> Result<DevicesView, Failure> {
        let this = self.shared.device().clone();
        if device == &this {
            return Err(Failure::new(
                "a device can't remove itself; remove it from another device",
            ));
        }
        let invited = self
            .shared
            .invite(device)
            .map_err(|e| shared_failed(&e))?
            .is_some();
        self.shared
            .remove_invite(device)
            .map_err(|e| shared_failed(&e))?;
        let trusted = self.trusted()?;
        let Some(found) = trusted.get(device) else {
            if invited {
                return self.devices();
            }
            return Err(Failure::new(format!(
                "`{device}` isn't paired with this device; `sietch devices` lists them"
            )));
        };
        let after = self
            .shared
            .position(device)
            .map_err(|e| shared_failed(&e))?
            .map_or(0, |at| at.sequence);
        let after = found.until.map_or(after, |until| until.min(after));
        let now = self.host.now();
        let keys = found.keys;
        self.shared
            .commit(now, |writer| writer.remove_peer(device, keys, now, after))
            .map_err(|e| shared_failed(&e))?;
        self.shared
            .remove_pin(device)
            .map_err(|e| shared_failed(&e))?;
        // Takes its read keys back and tells the other devices.
        self.start_records(Vec::new());
        self.devices()
    }

    /// Whose config a request is about: `None` for this device's own.
    pub(super) fn other_device(&self, device: Option<DeviceId>) -> Option<DeviceId> {
        device.filter(|device| device != self.shared.device())
    }

    pub(super) fn config_show(&self, device: Option<DeviceId>) -> Result<ConfigView, Failure> {
        let (dir, home) = (&self.paths.config_dir, &self.paths.home);
        let Some(device) = self.other_device(device) else {
            let files = settings::local_files(dir, home)?;
            return Ok(ConfigView {
                device: self.shared.device().clone(),
                home: home.clone(),
                files: ordered(files.into_iter().map(|(path, text)| ConfigFileView {
                    path,
                    text,
                    edited_at: None,
                })),
            });
        };
        let published = self
            .shared
            .config_files(&device)
            .map_err(|e| shared_failed(&e))?;
        if published.is_empty() {
            return Err(Failure::new(format!(
                "`{device}` hasn't published its settings: it isn't paired with this device, \
                 or hasn't run since it paired"
            )));
        }
        Ok(ConfigView {
            home: remote_home(&device),
            device,
            files: ordered(
                published
                    .into_iter()
                    .map(|(path, edited_at, text)| ConfigFileView {
                        path,
                        text,
                        edited_at: Some(edited_at),
                    }),
            ),
        })
    }

    /// Changes one of this device's config files. Another device's
    /// settings are its own: they are seen, never changed, from here.
    pub(super) fn config_set(
        &mut self,
        files: Vec<ConfigText>,
        summary: Option<String>,
    ) -> Result<Response, Failure> {
        if files.is_empty() {
            return Err(Failure::new("no config files to save"));
        }
        if let Some(bad) = files.iter().find(|f| !settings::is_config_path(&f.path)) {
            return Err(Failure::new(format!(
                "`{}` isn't a config file: use sietch.toml or conf.d/<name>.toml",
                bad.path
            )));
        }
        let (dir, home) = (self.paths.config_dir.clone(), self.paths.home.clone());
        let current = settings::local_files(&dir, &home)?;
        let writes: Vec<history::Write> = files
            .into_iter()
            .map(|file| (file.path, Some(file.text)))
            .collect();
        self.check_after(&current, &writes, true)?;
        let summary = summary.unwrap_or_else(|| {
            let names: Vec<&str> = writes
                .iter()
                .filter(|(name, text)| current.get(name) != text.as_ref())
                .map(|(name, _)| name.as_str())
                .collect();
            format!("Changed {}", names.join(", "))
        });
        let change = history::save_checked(
            &dir,
            &home,
            writes,
            summary,
            self.host.now(),
            Some(&current),
        )?
        .ok_or_else(history::unchanged)?;
        self.refresh_config();
        Ok(Response::ConfigSaved(change))
    }

    /// Checks the config `writes` would leave: it loads, it's still this
    /// device, and, with `tests`, no rule test fails that didn't before.
    pub(super) fn check_after(
        &self,
        current: &BTreeMap<String, String>,
        writes: &[history::Write],
        tests: bool,
    ) -> Result<sietch_config::Loaded, Failure> {
        let home = &self.paths.home;
        let after = history::after(current, writes);
        let loaded =
            settings::check_files(&after, home, self.shared.device()).map_err(|failure| {
                Failure {
                    message: "the change would break the config, so it wasn't made".to_owned(),
                    causes: std::iter::once(failure.message)
                        .chain(failure.causes)
                        .collect(),
                }
            })?;
        if tests {
            let before = settings::load_files(current, home).ok();
            let ctx = sietch_rules::EvalContext {
                now: self.host.now(),
            };
            let broken = loaded.newly_failing(before.as_ref(), &ctx);
            if !broken.is_empty() {
                return Err(Failure {
                    message: "not saved: the change would make rule tests fail".to_owned(),
                    causes: broken,
                });
            }
        }
        Ok(loaded)
    }

    /// Puts the config back as it was before change `id`. Tests aren't
    /// checked: going back has to work even when they'd fail.
    pub(super) fn config_revert(
        &mut self,
        id: u64,
        latest_only: bool,
    ) -> Result<Response, Failure> {
        let (dir, home) = (self.paths.config_dir.clone(), self.paths.home.clone());
        let current = settings::local_files(&dir, &home)?;
        let (change, writes) = history::reverting(&dir, &home, id, latest_only)?;
        self.check_after(&current, &writes, false)?;
        let summary = format!("Went back to before #{id} ({})", change.summary);
        let change = history::save_checked(
            &dir,
            &home,
            writes,
            summary,
            self.host.now(),
            Some(&current),
        )?
        .ok_or_else(history::unchanged)?;
        self.refresh_config();
        Ok(Response::ConfigSaved(change))
    }

    /// Another device's plans, as its records and settings say.
    pub(super) fn remote_status(&self, device: DeviceId) -> Result<StatusView, Failure> {
        let now = self.host.now();
        let tz = self.host.time_zone();
        let seen_at = self
            .shared
            .device_statuses()
            .map_err(|e| shared_failed(&e))?
            .into_iter()
            .find(|status| status.device == device)
            .map(|status| status.seen_at);
        let Some(config) = self.device_config(&device) else {
            return Err(Failure::new(if seen_at.is_some() {
                format!("`{device}` hasn't published its settings yet")
            } else {
                format!(
                    "nothing has been heard from `{device}`; `sietch devices` lists the devices \
                     paired with this one"
                )
            }));
        };
        let mut plans = Vec::new();
        for (plan, plan_config) in &config.plan {
            let status = self
                .shared
                .plan_status(&device, plan)
                .map_err(|e| shared_failed(&e))?;
            plans.push(PlanView {
                disconnected: false,
                plan: plan.clone(),
                destination: plan_config.destination.clone(),
                schedule: plan_config.schedule.to_string(),
                last_attempt: status.history.last_attempt,
                last_success: status.last_success,
                failures: status.history.failures,
                next: sietch_sched::next_run(plan_config.schedule, status.history, &tz),
                job: None,
                last_error: status.error,
                stale: sietch_sched::plan_is_stale(
                    plan_config.schedule,
                    status.last_success,
                    &tz,
                    now,
                ),
            });
        }
        Ok(StatusView {
            now,
            device,
            reading_own_records: false,
            other_device: true,
            stale: seen_at.is_some_and(|seen| sietch_sched::device_is_stale(seen, now)),
            seen_at,
            paused: false,
            conditions: sietch_sched::Conditions::default(),
            plans,
            config_problem: None,
        })
    }

    /// A device's plans, as its status and config say.
    fn device_plans(&self, device: &DeviceId) -> Result<Vec<PlanHealth>, Failure> {
        let now = self.host.now();
        let tz = self.host.time_zone();
        let config = self.device_config(device);
        let mut plans: Vec<_> = self
            .shared
            .plans_of(device)
            .map_err(|e| shared_failed(&e))?;
        if let Some(config) = &config {
            plans.extend(config.plan.keys().cloned());
        }
        plans.sort();
        plans.dedup();
        plans
            .into_iter()
            .map(|plan| {
                let status = self
                    .shared
                    .plan_status(device, &plan)
                    .map_err(|e| shared_failed(&e))?;
                let schedule = config
                    .as_ref()
                    .and_then(|config| config.plan.get(&plan))
                    .map(|plan| plan.schedule);
                Ok(PlanHealth {
                    failing: status.history.failures > 0,
                    stale: !(device == self.shared.device()
                        && config
                            .as_ref()
                            .is_some_and(|c| crate::volume::plan_waits(c, &plan)))
                        && schedule.is_some_and(|schedule| {
                            sietch_sched::plan_is_stale(schedule, status.last_success, &tz, now)
                        }),
                })
            })
            .collect()
    }

    /// A device's config: this device's as loaded, another's from the
    /// edits it published.
    pub(super) fn device_config(&self, device: &DeviceId) -> Option<Config> {
        if device == self.shared.device() {
            return self.config.loaded.as_ref().map(|l| l.config.clone());
        }
        remote_config(&self.shared, device)
    }
}

struct PlanHealth {
    failing: bool,
    stale: bool,
}

/// Config files as a device reads them: `sietch.toml` first.
fn ordered(files: impl Iterator<Item = ConfigFileView>) -> Vec<ConfigFileView> {
    let mut files: Vec<_> = files.collect();
    files.sort_by(|a, b| {
        (a.path != settings::MAIN, &a.path).cmp(&(b.path != settings::MAIN, &b.path))
    });
    files
}

fn count<T>(items: impl Iterator<Item = T>) -> u32 {
    u32::try_from(items.count()).unwrap_or(u32::MAX)
}

/// Another device's config, as it published it. `None` when it published
/// none, or it doesn't load.
pub(super) fn remote_config(shared: &sietch_store::Shared, device: &DeviceId) -> Option<Config> {
    let files = remote_files(shared, device).ok()?;
    settings::load_files(&files, &remote_home(device))
        .ok()
        .map(|loaded| loaded.config)
}

/// Another device's config files as it published them.
fn remote_files(
    shared: &sietch_store::Shared,
    device: &DeviceId,
) -> Result<BTreeMap<String, String>, Failure> {
    Ok(shared
        .config_files(device)
        .map_err(|e| shared_failed(&e))?
        .into_iter()
        .map(|(path, _, text)| (path, text))
        .collect())
}

/// What `~` stands for in another device's config, here: paths there mean
/// nothing on this computer, only their shape does.
pub(super) fn remote_home(device: &DeviceId) -> String {
    format!("/home/{device}")
}

/// The invite's destinations, with this computer's paths and passwords
/// where they differ.
fn destinations(
    mut destinations: BTreeMap<DestinationId, DestinationConfig>,
    paths: &BTreeMap<DestinationId, String>,
    passwords: &BTreeMap<DestinationId, SecretRef>,
) -> Result<BTreeMap<DestinationId, DestinationConfig>, Failure> {
    let unknown = |id: &DestinationId| {
        Failure::new(format!(
            "the invite has no destination `{id}`; it has: {}",
            destinations
                .keys()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ))
    };
    for id in paths.keys().chain(passwords.keys()) {
        if !destinations.contains_key(id) {
            return Err(unknown(id));
        }
    }
    for (id, dest) in &mut destinations {
        if let Some(path) = paths.get(id) {
            dest.settings
                .insert("path".to_owned(), toml::Value::String(path.clone()));
        }
        if let Some(password) = passwords.get(id) {
            dest.password = Some(password.clone());
        }
    }
    Ok(destinations)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_passwords_override_the_invite() {
        let config = Config::from_toml(
            r#"
[destination.nas]
plugin   = "local"
path     = "/mnt/nas"
"#,
            "/home/u",
        )
        .unwrap()
        .config;
        let nas = DestinationId::new("nas").unwrap();
        let usb = DestinationId::new("usb").unwrap();
        let joined = destinations(
            config.destination.clone(),
            &BTreeMap::from([(nas.clone(), "/media/nas".to_owned())]),
            &BTreeMap::from([(nas.clone(), SecretRef::new("env://MINE").unwrap())]),
        )
        .unwrap();
        assert_eq!(joined[&nas].settings["path"].as_str(), Some("/media/nas"));
        assert_eq!(
            joined[&nas].password.as_ref().map(SecretRef::as_str),
            Some("env://MINE")
        );
        let err = destinations(
            config.destination,
            &BTreeMap::from([(usb, "/x".to_owned())]),
            &BTreeMap::new(),
        )
        .unwrap_err();
        assert!(err.message.contains("no destination `usb`"), "{err:?}");
    }
}
