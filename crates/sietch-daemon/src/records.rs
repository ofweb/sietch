//! Reading every device's records from the destinations and writing this
//! device's: the work behind `sietch sync`, done off the core.
//!
//! Every destination is listed and read before any is written: the
//! administrator's records first, since they say which other devices are
//! members and which keys they sign with ([ADR 0011](../../docs/adr/0011-joining-members-and-settings.md)),
//! then every other device's, in order, starting from the latest checkpoint
//! for a device not seen before. Then this device makes its own changes
//! (admitting invited devices, on the administrator) and its records go to
//! each destination that doesn't have them yet. A record is never
//! overwritten; one that is there already must be the same.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use sietch_catalog::{DeviceKey, NONCE_LEN, PublicKey, RecordKey, Setup, Trust};
use sietch_config::DestinationConfig;
use sietch_proto::{DestinationSync, DeviceSync, Failure};
use sietch_repo::{Destination, DeviceRecords, State};
use sietch_secrets::Resolver;
use sietch_store::{Shared, SharedError};
use sietch_types::{DestinationId, DeviceId, Role, UnixTime};

use crate::settings::SettingsSync;

/// How often a device that has nothing else to record says it is still
/// running, so others can tell it from one that stopped.
const HEARTBEAT_EVERY: i64 = 6 * 3600;

/// What passes keep between them: each destination's record key, which
/// takes opening the repository to derive, and the records already known
/// to be in place.
#[derive(Default)]
pub struct RecordsCache {
    keys: HashMap<DestinationId, (String, RecordKey)>,
    published: HashSet<(DeviceId, DestinationId, u64)>,
}

/// One pass over every destination.
pub struct RecordsPass {
    pub device: DeviceId,
    pub key: DeviceKey,
    pub now: UnixTime,
    pub data_dir: PathBuf,
    pub config_dir: PathBuf,
    pub home: String,
    pub destinations: Vec<(DestinationId, DestinationConfig)>,
    pub secrets: Arc<Resolver>,
    pub cache: RecordsCache,
}

pub struct RecordsReport {
    pub destinations: Vec<DestinationSync>,
    pub cache: RecordsCache,
    /// What the edits of this device's settings did.
    pub settings: SettingsSync,
}

fn shared_failed(err: &SharedError) -> Failure {
    crate::failure("the shared database failed", err)
}

/// A destination whose records could be listed.
struct Reached {
    /// Where its report is.
    at: usize,
    id: DestinationId,
    dest: Destination,
    key: RecordKey,
    listed: BTreeMap<DeviceId, DeviceRecords>,
}

/// Reads and writes records in every destination.
pub fn run(pass: RecordsPass) -> RecordsReport {
    let RecordsPass {
        device,
        key,
        now,
        data_dir,
        config_dir,
        home,
        destinations,
        secrets,
        mut cache,
    } = pass;
    let mut settings = SettingsSync::default();
    let mut shared = match crate::open_shared(&data_dir, device.clone()) {
        Ok(shared) => shared,
        Err(failure) => {
            return RecordsReport {
                destinations: destinations
                    .into_iter()
                    .map(|(destination, _)| DestinationSync {
                        destination,
                        published: 0,
                        devices: Vec::new(),
                        problem: Some(failure.clone()),
                    })
                    .collect(),
                cache,
                settings,
            };
        }
    };
    let mut pass = Pass {
        shared: &mut shared,
        key: &key,
        now,
        home: &home,
        secrets: &secrets,
        cache: &mut cache,
    };
    let mut results = Vec::new();
    let mut reached = Vec::new();
    for (id, config) in destinations {
        let mut sync = DestinationSync {
            destination: id.clone(),
            published: 0,
            devices: Vec::new(),
            problem: None,
        };
        match pass.list(&id, &config) {
            Ok((dest, key, listed)) => reached.push(Reached {
                at: results.len(),
                id,
                dest,
                key,
                listed,
            }),
            Err(failure) => sync.problem = Some(failure),
        }
        results.push(sync);
    }

    // The administrator's records first, from every destination: they say
    // whose records count.
    let administrator = pass.shared.administrator().ok().flatten();
    let first = administrator.as_ref().map(|(admin, _)| admin);
    for round in [true, false] {
        for place in &reached {
            for (from, records) in &place.listed {
                if (Some(from) == first) == round {
                    let sync = pass.read_device(&place.dest, &place.key, from, records);
                    results[place.at].devices.push(sync);
                }
            }
        }
    }

    // A device none of whose reachable destinations know it is a new one.
    // Without any destination to look in, it waits: its records may be in
    // one that is unplugged.
    if !reached.is_empty()
        && matches!(pass.shared.position(&device), Ok(None))
        && let Err(err) = pass.shared.start_new_device()
    {
        eprintln!("{}", shared_failed(&err).one_line());
    }

    if matches!(pass.shared.position(&device), Ok(Some(_))) {
        for (joined, outcome) in pass.admit_joiners(&reached) {
            for place in &reached {
                let Some(records) = place.listed.get(&joined) else {
                    continue;
                };
                let sync = match &outcome {
                    // Its records count now.
                    Ok(()) => pass.read_device(&place.dest, &place.key, &joined, records),
                    Err(problem) => DeviceSync {
                        device: joined.clone(),
                        position: None,
                        applied: 0,
                        problem: Some(problem.clone()),
                        ignored: None,
                    },
                };
                let devices = &mut results[place.at].devices;
                devices.retain(|known| known.device != joined);
                devices.push(sync);
            }
        }
        if let Err(err) = pass.adopt_administrator() {
            eprintln!("{}", shared_failed(&err).one_line());
        }
        settings = crate::settings::sync(pass.shared, &config_dir, &home, now);
        if let Err(err) = pass.heartbeat() {
            eprintln!("{}", shared_failed(&err).one_line());
        }
    }

    for place in &reached {
        match pass.publish(
            &place.id,
            &place.dest,
            &place.key,
            place.listed.get(&device),
        ) {
            Ok(published) => results[place.at].published = published,
            Err(failure) => results[place.at].problem = Some(failure),
        }
    }
    for sync in &mut results {
        sync.devices.sort_by(|a, b| a.device.cmp(&b.device));
    }
    RecordsReport {
        destinations: results,
        cache,
        settings,
    }
}

struct Pass<'a> {
    shared: &'a mut Shared,
    key: &'a DeviceKey,
    now: UnixTime,
    home: &'a str,
    secrets: &'a Resolver,
    cache: &'a mut RecordsCache,
}

impl Pass<'_> {
    /// Opens a destination and lists every device's records in it.
    fn list(
        &mut self,
        id: &DestinationId,
        config: &DestinationConfig,
    ) -> Result<(Destination, RecordKey, BTreeMap<DeviceId, DeviceRecords>), Failure> {
        let storage = config
            .storage(self.home)
            .map_err(|problem| Failure::new(format!("destination `{id}`: {problem}")))?;
        let dest = Destination::from_config(&storage);
        match dest.state() {
            State::Unreachable(err) => {
                return Err(crate::failure(format!("can't reach `{id}`"), &err));
            }
            State::Empty => {
                return Err(Failure::new(format!(
                    "`{id}` doesn't hold a repository yet; `sietch dest init {id}` makes one"
                )));
            }
            State::Ready => {}
        }
        let key = self.record_key(id, config, &dest)?;
        let listed = dest
            .list_records()
            .map_err(|err| crate::failure(format!("can't list the records in `{id}`"), &err))?;
        Ok((dest, key, listed))
    }

    fn record_key(
        &mut self,
        id: &DestinationId,
        config: &DestinationConfig,
        dest: &Destination,
    ) -> Result<RecordKey, Failure> {
        let location = dest.location();
        if let Some((known, key)) = self.cache.keys.get(id)
            && *known == location
        {
            return Ok(key.clone());
        }
        let failed = || format!("can't open destination `{id}`");
        let password = self
            .secrets
            .resolve(&config.password)
            .map_err(|err| crate::failure(failed(), &err))?;
        let repo = dest
            .open(password.expose())
            .map_err(|err| crate::failure(failed(), &err))?;
        let key = RecordKey::derive(&repo.master_key());
        self.cache.keys.insert(id.clone(), (location, key.clone()));
        Ok(key)
    }

    /// How far `device`'s records are trusted, from what this device knows
    /// of the setup now.
    fn trust(&self, device: &DeviceId) -> Result<Trust, SharedError> {
        let administrator = self.shared.administrator()?;
        let members = self.shared.members()?;
        let setup = Setup {
            this: self.shared.device(),
            own_key: self.key.public(),
            administrator: administrator.as_ref().map(|(device, key)| (device, *key)),
            members: &members,
        };
        Ok(setup.trust(device))
    }

    /// Before a setup has an administrator: the key `device` published,
    /// trusted the first time it's seen.
    fn first_sight_key(
        &self,
        dest: &Destination,
        device: &DeviceId,
        records: &DeviceRecords,
    ) -> Result<PublicKey, String> {
        if let Some(known) = self.shared.device_key(device).map_err(|e| e.to_string())? {
            return Ok(known);
        }
        if !records.public_key {
            return Err("it hasn't published its key".to_owned());
        }
        let text = dest
            .read_public_key(device)
            .map_err(|err| format!("its key can't be read: {err}"))?;
        let key = PublicKey::from_file(&text).map_err(|err| format!("its key: {err}"))?;
        self.shared
            .trust_device_key(device, key)
            .map_err(|err| err.to_string())?;
        Ok(key)
    }

    /// Applies `device`'s records that come after what this device has.
    fn read_device(
        &mut self,
        dest: &Destination,
        key: &RecordKey,
        device: &DeviceId,
        records: &DeviceRecords,
    ) -> DeviceSync {
        let mut sync = DeviceSync {
            device: device.clone(),
            position: None,
            applied: 0,
            problem: None,
            ignored: None,
        };
        let outcome = match self.trust(device) {
            Ok(Trust::NotMember) => {
                sync.ignored = Some(if records.join {
                    "it is waiting to join the setup".to_owned()
                } else {
                    "it isn't a member of the setup".to_owned()
                });
                Ok(())
            }
            Ok(Trust::Key { key: public, until }) => {
                let counted = match until {
                    Some(until) => {
                        if records.records.range(until + 1..).next().is_some() {
                            sync.ignored = Some(format!(
                                "it was removed from the setup: its records after {until} don't \
                                 count"
                            ));
                        }
                        &DeviceRecords {
                            records: records
                                .records
                                .range(..=until)
                                .map(|(s, k)| (*s, *k))
                                .collect(),
                            ..records.clone()
                        }
                    }
                    None => records,
                };
                self.apply_new(dest, key, device, counted, Some(public), &mut sync)
            }
            Ok(Trust::FirstSight) => self.apply_new(dest, key, device, records, None, &mut sync),
            Err(err) => Err(err.to_string()),
        };
        if let Err(problem) = outcome {
            sync.problem = Some(problem);
        }
        sync.position = self
            .shared
            .position(device)
            .ok()
            .flatten()
            .map(|p| p.sequence);
        sync
    }

    /// Applies the records after this device's position, checked with
    /// `public`, or with the key the device published when it's `None`.
    fn apply_new(
        &mut self,
        dest: &Destination,
        key: &RecordKey,
        device: &DeviceId,
        records: &DeviceRecords,
        public: Option<PublicKey>,
        sync: &mut DeviceSync,
    ) -> Result<(), String> {
        let at = self
            .shared
            .position(device)
            .map_err(|e| e.to_string())?
            .map(|p| p.sequence);
        if records.records.is_empty() {
            // Only its key so far.
            return Ok(());
        }
        let checkpoint = records.latest_checkpoint();
        let mut next = match at {
            Some(at) if records.records.contains_key(&(at + 1)) => at + 1,
            // Behind, and the next record is gone: a later checkpoint has
            // everything.
            Some(at) => match checkpoint {
                Some(checkpoint) if checkpoint > at => checkpoint,
                _ => return Self::missing(records, at + 1),
            },
            None => match checkpoint {
                Some(checkpoint) => checkpoint,
                None => return Err("there is no checkpoint to start from".to_owned()),
            },
        };
        let public = match public {
            Some(public) => public,
            None => self.first_sight_key(dest, device, records)?,
        };
        while let Some(&kind) = records.records.get(&next) {
            let bytes = dest
                .read_record(device, next, kind)
                .map_err(|err| format!("record {next} can't be read: {err}"))?;
            let (header, body) = sietch_catalog::open(&bytes, key, &public)
                .map_err(|err| format!("record {next} is refused: {err}"))?;
            header
                .expect(device, next, kind)
                .map_err(|err| format!("record {next} is refused: {err}"))?;
            self.shared
                .apply(&header, &body)
                .map_err(|err| format!("record {next} is refused: {err}"))?;
            sync.applied += 1;
            next += 1;
        }
        Self::missing(records, next)
    }

    /// Fails if there are records after `next`, which is missing.
    fn missing(records: &DeviceRecords, next: u64) -> Result<(), String> {
        match records.records.range(next..).next() {
            Some((found, _)) => Err(format!("record {next} is missing (found {found})")),
            None => Ok(()),
        }
    }

    /// On the administrator: adds each invited device whose join proof
    /// holds to the member list. Returns the devices that tried, and
    /// whether they got in.
    fn admit_joiners(&mut self, reached: &[Reached]) -> Vec<(DeviceId, Result<(), String>)> {
        let this = self.shared.device().clone();
        let is_administrator = matches!(
            self.shared.administrator(),
            Ok(Some((administrator, _))) if administrator == this
        );
        let invited = match self.shared.invited() {
            Ok(invited) if is_administrator => invited,
            Ok(_) => return Vec::new(),
            Err(err) => {
                eprintln!("{}", shared_failed(&err).one_line());
                return Vec::new();
            }
        };
        let mut outcomes = Vec::new();
        for device in invited {
            let Some(place) = reached.iter().find(|place| {
                place
                    .listed
                    .get(&device)
                    .is_some_and(|records| records.join && records.public_key)
            }) else {
                continue;
            };
            let outcome = self.admit(&place.dest, &device);
            outcomes.push((device, outcome));
        }
        outcomes
    }

    fn admit(&mut self, dest: &Destination, device: &DeviceId) -> Result<(), String> {
        let Some(secret) = self.shared.invite(device).map_err(|e| e.to_string())? else {
            return Ok(());
        };
        let key = dest
            .read_public_key(device)
            .map_err(|err| format!("its key can't be read: {err}"))
            .and_then(|text| {
                PublicKey::from_file(&text).map_err(|err| format!("its key: {err}"))
            })?;
        let proof = dest
            .read_join(device)
            .map_err(|err| format!("its join proof can't be read: {err}"))
            .and_then(|text| {
                sietch_catalog::parse_join_file(&text)
                    .map_err(|err| format!("its join proof: {err}"))
            })?;
        if !sietch_catalog::join_proof_holds(&secret, device.as_str(), key, &proof) {
            return Err(
                "it tried to join, but not with the invite this device made for it".to_owned(),
            );
        }
        let now = self.now;
        self.shared
            .commit(now, |writer| {
                writer.add_member(device, key, Role::Member, now)
            })
            .map_err(|err| err.to_string())?;
        self.shared
            .remove_invite(device)
            .map_err(|err| err.to_string())?;
        eprintln!("device `{device}` joined the setup");
        Ok(())
    }

    /// Before this device knows of an administrator: a device whose
    /// records list itself as the administrator and this device, with its
    /// key, as a member, is taken for the setup's administrator. Its key
    /// was trusted on first sight, as every other key so far.
    fn adopt_administrator(&mut self) -> Result<(), SharedError> {
        if self.shared.administrator()?.is_some() {
            return Ok(());
        }
        let this = self.shared.device().clone();
        let own = self.key.public();
        for (device, _) in self.shared.positions()? {
            if device == this {
                continue;
            }
            let Some(key) = self.shared.device_key(&device)? else {
                continue;
            };
            let listed = self.shared.members_listed_by(&device)?;
            let current = |member: &&sietch_catalog::Member| member.removed.is_none();
            let administers = listed.iter().filter(current).any(|member| {
                member.device == device && member.role == Role::Administrator && member.key == key
            });
            let lists_this = listed
                .iter()
                .filter(current)
                .any(|member| member.device == this && member.key == own);
            if administers && lists_this {
                self.shared.set_administrator(&device, key)?;
                eprintln!("device `{device}` administers the setup");
                return Ok(());
            }
        }
        Ok(())
    }

    /// Says this device is still running, when it hasn't said anything
    /// for a while.
    fn heartbeat(&mut self) -> Result<(), SharedError> {
        let this = self.shared.device().clone();
        let seen = self
            .shared
            .device_statuses()?
            .into_iter()
            .find(|status| status.device == this)
            .map(|status| status.seen_at.as_secs());
        if seen.is_none_or(|seen| self.now.as_secs() - seen >= HEARTBEAT_EVERY) {
            self.shared.commit(self.now, |_| Ok(()))?;
        }
        Ok(())
    }

    /// Writes this device's unpublished records; returns how many.
    fn publish(
        &mut self,
        id: &DestinationId,
        dest: &Destination,
        key: &RecordKey,
        there: Option<&DeviceRecords>,
    ) -> Result<u64, Failure> {
        let device = self.shared.device().clone();
        if self
            .shared
            .position(&device)
            .map_err(|e| shared_failed(&e))?
            .is_none()
        {
            return Ok(0);
        }
        let write_failed = |err: &dyn std::error::Error| {
            crate::failure(format!("can't write records to `{id}`"), err)
        };
        if !there.is_some_and(|there| there.public_key) {
            dest.write_public_key(&device, &self.key.public().to_file())
                .map_err(|err| write_failed(&err))?;
        }
        if let Some(proof) = self.joining().map_err(|e| shared_failed(&e))? {
            dest.write_join(&device, &sietch_catalog::join_file(&proof))
                .map_err(|err| write_failed(&err))?;
        }
        let mut published = 0;
        for record in self.shared.outbox(0).map_err(|e| shared_failed(&e))? {
            let sequence = record.header.sequence;
            let done = (device.clone(), id.clone(), sequence);
            if self.cache.published.contains(&done) {
                continue;
            }
            if let Some(&kind) = there.and_then(|there| there.records.get(&sequence)) {
                let same = dest
                    .read_record(&device, sequence, kind)
                    .ok()
                    .and_then(|bytes| sietch_catalog::open(&bytes, key, &self.key.public()).ok())
                    .is_some_and(|(header, body)| header == record.header && body == record.body);
                if !same {
                    return Err(Failure::new(format!(
                        "record {sequence} of device `{device}` in `{id}` isn't the one this \
                         device wrote: another computer may be using the id `{device}`; give \
                         one of them another `[device] id`"
                    )));
                }
            } else {
                let mut nonce = [0_u8; NONCE_LEN];
                getrandom::fill(&mut nonce)
                    .map_err(|err| Failure::new(format!("can't make a nonce: {err}")))?;
                let sealed =
                    sietch_catalog::seal(&record.header, &record.body, key, self.key, nonce);
                dest.write_record(&device, sequence, record.header.kind, &sealed)
                    .map_err(|err| write_failed(&err))?;
                published += 1;
            }
            self.cache.published.insert(done);
        }
        Ok(published)
    }

    /// The proof to publish while this device has joined a setup and isn't
    /// on its member list yet.
    fn joining(&self) -> Result<Option<[u8; 32]>, SharedError> {
        let Some(proof) = self.shared.join_proof()? else {
            return Ok(None);
        };
        let this = self.shared.device();
        let member = self
            .shared
            .members()?
            .into_iter()
            .any(|member| &member.device == this && member.removed.is_none());
        Ok((!member).then_some(proof))
    }
}
