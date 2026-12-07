//! Requests about the setup: inviting a device, joining with an invite,
//! the member list ([ADR 0011](../../../docs/adr/0011-joining-members-and-settings.md)).

use std::collections::BTreeMap;

use sietch_catalog::PublicKey;
use sietch_config::{Config, DestinationConfig, INVITE_VERSION, Invite};
use sietch_proto::{
    ConfigFileView, ConfigView, DeviceView, DevicesView, Failure, PlanView, Response, StatusView,
};
use sietch_types::{DestinationId, DeviceId, Role, SecretRef, UnixTime};

use super::{Core, shared_failed};
use crate::host::Host;
use crate::runner::Runner;
use crate::{config, settings};

/// Asked of a device that isn't the setup's administrator.
fn not_administrator(administrator: &DeviceId) -> Failure {
    Failure::new(format!(
        "only the setup's administrator, `{administrator}`, can do that"
    ))
}

impl<H: Host, R: Runner> Core<H, R> {
    /// This device's key, or a failure that says why it can't be read.
    fn own_key(&self) -> Result<sietch_catalog::DeviceKey, Failure> {
        crate::device_key(&self.paths.config_dir)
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
        let key = self.own_key()?.public();
        let now = self.host.now();
        match self.shared.administrator().map_err(|e| shared_failed(&e))? {
            Some((administrator, _)) if administrator != this => {
                return Err(not_administrator(&administrator));
            }
            Some(_) => {}
            None => self.become_administrator(key, now)?,
        }
        let members = self.shared.members().map_err(|e| shared_failed(&e))?;
        if members
            .iter()
            .any(|member| &member.device == device && member.removed.is_none())
        {
            return Err(Failure::new(format!(
                "`{device}` is already a member of the setup"
            )));
        }
        let mut secret = [0_u8; 32];
        getrandom::fill(&mut secret)
            .map_err(|err| Failure::new(format!("can't make the invite's secret: {err}")))?;
        self.shared
            .add_invite(device, &secret, now)
            .map_err(|e| shared_failed(&e))?;
        let invite = Invite {
            sietch_invite: INVITE_VERSION,
            device: device.clone(),
            administrator: this.clone(),
            administrator_key: key.to_string(),
            secret: hex::encode(secret),
            destination: loaded.config.destination.clone(),
        };
        // Publish the member list, so the new device finds it.
        self.start_records(Vec::new());
        Ok(Response::Invited {
            device: device.clone(),
            administrator: this,
            invite: invite.to_text(),
        })
    }

    /// The first invite makes this device the administrator. Every device
    /// it already reads records from stays a member.
    fn become_administrator(&mut self, key: PublicKey, now: UnixTime) -> Result<(), Failure> {
        let this = self.shared.device().clone();
        let mut known = Vec::new();
        for (device, _) in self.shared.positions().map_err(|e| shared_failed(&e))? {
            if device == this {
                continue;
            }
            if let Some(key) = self
                .shared
                .device_key(&device)
                .map_err(|e| shared_failed(&e))?
            {
                known.push((device, key));
            }
        }
        self.shared
            .commit(now, |writer| {
                writer.add_member(&this, key, Role::Administrator, now)?;
                for (device, key) in &known {
                    writer.add_member(device, *key, Role::Member, now)?;
                }
                Ok(())
            })
            .map_err(|e| shared_failed(&e))?;
        self.shared
            .set_administrator(&this, key)
            .map_err(|e| shared_failed(&e))?;
        eprintln!("this device, `{this}`, administers the setup");
        Ok(())
    }

    pub(super) fn join(
        &mut self,
        file: &str,
        paths: &BTreeMap<DestinationId, String>,
        passwords: &BTreeMap<DestinationId, SecretRef>,
    ) -> Result<Response, Failure> {
        let text = std::fs::read_to_string(file)
            .map_err(|err| crate::failure(format!("can't read {file}"), &err))?;
        let invite = Invite::parse(&text)
            .map_err(|problem| Failure::new(format!("{file} isn't a sietch invite: {problem}")))?;
        let administrator_key = hex::decode(&invite.administrator_key)
            .ok()
            .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
            .and_then(|bytes| PublicKey::from_bytes(&bytes).ok())
            .ok_or_else(|| Failure::new("the invite's administrator key is damaged"))?;
        let secret = hex::decode(&invite.secret)
            .ok()
            .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
            .ok_or_else(|| Failure::new("the invite's secret is damaged"))?;
        match self.shared.administrator().map_err(|e| shared_failed(&e))? {
            Some((known, key)) if known == invite.administrator && key == administrator_key => {}
            Some((known, _)) => {
                return Err(Failure::new(format!(
                    "this device is already in the setup `{known}` administers"
                )));
            }
            None => {}
        }
        let destinations = destinations(invite.destination.clone(), paths, passwords)?;
        let file = self.write_joined_config(&invite.device, &destinations)?;
        // The config names the device now: its records are the invite's.
        self.refresh_config();
        let key = self.own_key()?.public();
        self.shared
            .set_administrator(&invite.administrator, administrator_key)
            .map_err(|e| shared_failed(&e))?;
        self.shared
            .set_join_proof(&sietch_catalog::join_proof(
                &secret,
                invite.device.as_str(),
                key,
            ))
            .map_err(|e| shared_failed(&e))?;
        self.start_records(Vec::new());
        Ok(Response::Joined {
            device: invite.device,
            administrator: invite.administrator,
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
        config::write_atomic(&main, &new, home)?;
        Ok(config::name(dir, &main, home))
    }

    pub(super) fn devices(&self) -> Result<DevicesView, Failure> {
        let now = self.host.now();
        let this = self.shared.device().clone();
        let administrator = self
            .shared
            .administrator()
            .map_err(|e| shared_failed(&e))?
            .map(|(device, _)| device);
        let members = self.shared.members().map_err(|e| shared_failed(&e))?;
        let statuses = self
            .shared
            .device_statuses()
            .map_err(|e| shared_failed(&e))?;
        let mut devices: BTreeMap<DeviceId, DeviceView> = BTreeMap::new();
        let blank = |device: &DeviceId| DeviceView {
            device: device.clone(),
            role: None,
            this: device == &this,
            seen_at: None,
            sietch_version: None,
            removed_at: None,
            stale: false,
            plans: 0,
            failing: 0,
            stale_plans: 0,
        };
        // With an administrator, the member list says who is in the setup;
        // without one, every device whose records this one reads.
        for member in &members {
            let view = devices
                .entry(member.device.clone())
                .or_insert_with(|| blank(&member.device));
            view.role = Some(member.role);
            view.removed_at = member.removed.map(|removed| removed.at);
        }
        for status in statuses {
            if administrator.is_some() && !devices.contains_key(&status.device) {
                continue;
            }
            let view = devices
                .entry(status.device.clone())
                .or_insert_with(|| blank(&status.device));
            view.seen_at = Some(status.seen_at);
            view.sietch_version = Some(status.sietch_version);
        }
        devices.entry(this.clone()).or_insert_with(|| blank(&this));
        for view in devices.values_mut() {
            let plans = self.device_plans(&view.device)?;
            view.plans = u32::try_from(plans.len()).unwrap_or(u32::MAX);
            view.failing = count(plans.iter().filter(|plan| plan.failing));
            view.stale_plans = count(plans.iter().filter(|plan| plan.stale));
            view.stale = !view.this
                && view.removed_at.is_none()
                && view
                    .seen_at
                    .is_some_and(|seen| sietch_sched::device_is_stale(seen, now));
        }
        let invited = if administrator.as_ref() == Some(&this) {
            self.shared.invited().map_err(|e| shared_failed(&e))?
        } else {
            Vec::new()
        };
        Ok(DevicesView {
            now,
            administrator,
            devices: devices.into_values().collect(),
            invited,
        })
    }

    pub(super) fn remove_device(&mut self, device: &DeviceId) -> Result<DevicesView, Failure> {
        let this = self.shared.device().clone();
        match self.shared.administrator().map_err(|e| shared_failed(&e))? {
            Some((administrator, _)) if administrator == this => {}
            Some((administrator, _)) => return Err(not_administrator(&administrator)),
            None => {
                return Err(Failure::new(
                    "the setup has no administrator yet: the first device to invite another \
                     becomes it",
                ));
            }
        }
        if device == &this {
            return Err(Failure::new(
                "the administrator can't remove itself from the setup",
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
        let after = self
            .shared
            .position(device)
            .map_err(|e| shared_failed(&e))?
            .map_or(0, |at| at.sequence);
        let now = self.host.now();
        let (removed, _) = self
            .shared
            .commit(now, |writer| writer.remove_member(device, now, after))
            .map_err(|e| shared_failed(&e))?;
        if !removed && !invited {
            return Err(Failure::new(format!(
                "`{device}` isn't a member of the setup"
            )));
        }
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
                    edited_by: None,
                    edited_at: None,
                })),
            });
        };
        let holding = self
            .shared
            .effective_config(&device)
            .map_err(|e| shared_failed(&e))?;
        if holding.is_empty() {
            return Err(Failure::new(format!(
                "`{device}` hasn't published its settings: it isn't a member yet, or hasn't \
                 run since it joined"
            )));
        }
        Ok(ConfigView {
            home: remote_home(&device),
            device,
            files: ordered(holding.into_iter().filter_map(|(path, edit)| {
                Some(ConfigFileView {
                    path,
                    text: edit.text?,
                    edited_by: Some(edit.editor),
                    edited_at: Some(edit.edited_at),
                })
            })),
        })
    }

    pub(super) fn config_set(
        &mut self,
        device: Option<DeviceId>,
        path: &str,
        text: String,
    ) -> Result<Response, Failure> {
        if !settings::is_config_path(path) {
            return Err(Failure::new(format!(
                "`{path}` isn't a config file: use sietch.toml or conf.d/<name>.toml"
            )));
        }
        let (dir, home) = (self.paths.config_dir.clone(), self.paths.home.clone());
        let broken = |failure: Failure| Failure {
            message: "the change would break the config, so it wasn't made".to_owned(),
            causes: std::iter::once(failure.message)
                .chain(failure.causes)
                .collect(),
        };
        let Some(device) = self.other_device(device) else {
            let mut files = settings::local_files(&dir, &home)?;
            files.insert(path.to_owned(), text.clone());
            settings::load_files(&files, &home).map_err(broken)?;
            let file = dir.join(path);
            if let Some(parent) = file.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|err| crate::failure("can't make conf.d", &err))?;
            }
            config::write_atomic(&file, &text, &home)?;
            self.refresh_config();
            return Ok(Response::ConfigChanged {
                file: path.to_owned(),
            });
        };
        let this = self.shared.device().clone();
        match self.shared.administrator().map_err(|e| shared_failed(&e))? {
            Some((administrator, _)) if administrator == this => {}
            Some((administrator, _)) => return Err(not_administrator(&administrator)),
            None => {
                return Err(Failure::new(
                    "only a setup's administrator changes other devices' settings, and this \
                     setup has none yet",
                ));
            }
        }
        let mut files = remote_files(&self.shared, &device)?;
        if files.is_empty() {
            return Err(Failure::new(format!(
                "`{device}` hasn't published its settings yet, so there's nothing to change"
            )));
        }
        files.insert(path.to_owned(), text.clone());
        settings::check_files(&files, &remote_home(&device), &device).map_err(broken)?;
        let now = self.host.now();
        self.shared
            .commit(now, |writer| {
                writer.edit_config(&device, path, now, Some(&text))
            })
            .map_err(|e| shared_failed(&e))?;
        self.start_records(Vec::new());
        Ok(Response::ConfigChanged {
            file: format!("{path} of `{device}`"),
        })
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
                format!("nothing has been heard from `{device}`; `sietch devices` lists the setup")
            }));
        };
        let mut plans = Vec::new();
        for (plan, plan_config) in &config.plan {
            let status = self
                .shared
                .plan_status(&device, plan)
                .map_err(|e| shared_failed(&e))?;
            plans.push(PlanView {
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
                    stale: schedule.is_some_and(|schedule| {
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

/// Another device's config, from the edits of its files that hold. `None`
/// when it published none, or they don't load.
pub(super) fn remote_config(shared: &sietch_store::Shared, device: &DeviceId) -> Option<Config> {
    let files = remote_files(shared, device).ok()?;
    settings::load_files(&files, &remote_home(device))
        .ok()
        .map(|loaded| loaded.config)
}

/// Another device's config files as the edits that hold have them.
fn remote_files(
    shared: &sietch_store::Shared,
    device: &DeviceId,
) -> Result<BTreeMap<String, String>, Failure> {
    Ok(shared
        .effective_config(device)
        .map_err(|e| shared_failed(&e))?
        .into_iter()
        .filter_map(|(path, edit)| edit.text.map(|text| (path, text)))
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
            dest.password = password.clone();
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
password = "env://NAS"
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
        assert_eq!(joined[&nas].password.as_str(), "env://MINE");
        let err = destinations(
            config.destination,
            &BTreeMap::from([(usb, "/x".to_owned())]),
            &BTreeMap::new(),
        )
        .unwrap_err();
        assert!(err.message.contains("no destination `usb`"), "{err:?}");
    }
}
