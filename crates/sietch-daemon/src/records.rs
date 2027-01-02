//! Reading every device's records from the destinations and writing this
//! device's: the work behind `sietch sync`, done off the core
//! ([ADR 0011](../../.workflow/decisions/adr/0011-devices-and-read-keys.md)).
//!
//! Every destination is listed before anything is written. Then the records
//! of every device this one trusts are read, nearest first: a device's
//! records say which devices it paired with, and those are trusted next.
//! Each device's records are encrypted with a key derived from its own
//! repository, so reading them takes the read key it sealed for this device.
//!
//! Then this device does its own part: it lists the devices that joined
//! with its invites, publishes its settings, gives every trusted device a
//! read key to its own repositories and takes them back from removed ones,
//! and writes its records to each destination that doesn't have them yet.
//! A record is never overwritten; one that is there already must be the
//! same.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use sietch_catalog::{DeviceKey, NONCE_LEN, PublicKeys, RecordKey, Trusted};
use sietch_config::DestinationConfig;
use sietch_proto::{DestinationSync, DeviceSync, Failure};
use sietch_repo::{Destination, DeviceRecords, State};
use sietch_secrets::Resolver;
use sietch_store::{Shared, SharedError};
use sietch_types::{DestinationId, DeviceId, UnixTime};

use crate::access::{self, Access};

/// How often a device that has nothing else to record says it is still
/// running, so others can tell it from one that stopped.
const HEARTBEAT_EVERY: i64 = 6 * 3600;

/// What passes keep between them: each repository's record key, which
/// takes opening the repository to derive, the records already known to be
/// in place, and the read keys already taken back.
#[derive(Default)]
pub struct RecordsCache {
    keys: HashMap<(DestinationId, DeviceId), (String, RecordKey)>,
    published: HashSet<(DeviceId, DestinationId, u64)>,
    unkeyed: HashSet<(DestinationId, DeviceId)>,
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
    /// Why this device's settings weren't published.
    pub settings: Option<Failure>,
}

fn shared_failed(err: &SharedError) -> Failure {
    crate::failure("the shared database failed", err)
}

/// A destination whose records could be listed.
struct Reached {
    /// Where its report is.
    at: usize,
    id: DestinationId,
    config: DestinationConfig,
    place: Destination,
    /// Why this device can't write records here, if it can't: it has no
    /// repository of its own here yet.
    unwritable: Option<Failure>,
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
                settings: None,
            };
        }
    };
    let cfg = crate::read_sources(&config_dir, &home)
        .and_then(|files| crate::load(&config_dir, &home, &files, None))
        .map(|l| l.config)
        .unwrap_or_default();
    let access = Access {
        device: &device,
        key: &key,
        secrets: &secrets,
        home: &home,
        data_dir: &data_dir,
        config: &cfg,
    };
    let mut pass = Pass {
        shared: &mut shared,
        access,
        now,
        cache: &mut cache,
        syncs: BTreeMap::new(),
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
        if config.volume.as_ref().is_some_and(crate::volume::absent) {
            continue;
        }
        match pass.list(&id, &config) {
            Ok((place, unwritable, listed)) => reached.push(Reached {
                at: results.len(),
                id,
                config,
                place,
                unwritable,
                listed,
            }),
            Err(failure) => sync.problem = Some(failure),
        }
        results.push(sync);
    }

    pass.read_all(&reached);

    // A device none of whose reachable destinations know it is a new one.
    // Without any destination to look in, it waits: its records may be in
    // one that is unplugged.
    if !reached.is_empty()
        && matches!(pass.shared.position(&device), Ok(None))
        && let Err(err) = pass.shared.start_new_device()
    {
        eprintln!("{}", shared_failed(&err).one_line());
    }

    let mut settings = None;
    if matches!(pass.shared.position(&device), Ok(Some(_))) {
        if pass.admit_joiners(&reached) | pass.list_pinned() {
            // Their records count now.
            pass.read_all(&reached);
        }
        if let Err(failure) = pass.joined() {
            eprintln!("{}", failure.one_line());
        }
        settings = crate::settings::publish(pass.shared, &config_dir, &home, now).err();
        if let Err(err) = pass.heartbeat() {
            eprintln!("{}", shared_failed(&err).one_line());
        }
    }

    let trusted = pass.trusted().unwrap_or_default();
    for place in &reached {
        let outcome = pass.publish(place).and_then(|published| {
            pass.give_read_keys(place, &trusted)?;
            Ok(published)
        });
        match outcome {
            Ok(published) => results[place.at].published = published,
            Err(failure) => results[place.at].problem = Some(failure),
        }
    }
    let syncs = std::mem::take(&mut pass.syncs);
    for ((at, _), sync) in syncs {
        results[at].devices.push(sync);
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
    access: Access<'a>,
    now: UnixTime,
    cache: &'a mut RecordsCache,
    /// What reading each device in each destination came to, by the
    /// destination's place in the report.
    syncs: BTreeMap<(usize, DeviceId), DeviceSync>,
}

impl Pass<'_> {
    fn this(&self) -> &DeviceId {
        self.access.device
    }

    /// Lists every device's records in a destination, and whether this
    /// device has a repository there to write its own.
    #[expect(
        clippy::type_complexity,
        reason = "one caller, which takes the tuple apart at once"
    )]
    fn list(
        &mut self,
        id: &DestinationId,
        config: &DestinationConfig,
    ) -> Result<
        (
            Destination,
            Option<Failure>,
            BTreeMap<DeviceId, DeviceRecords>,
        ),
        Failure,
    > {
        let place = access::place(
            id,
            config,
            self.access.config,
            self.access.home,
            self.access.data_dir,
            &access::resolving(self.access.secrets),
        )?;
        place
            .storage()
            .info()
            .map_err(|err| crate::failure(format!("can't reach `{id}`"), &err))?;
        let own = access::repository(id, &place, self.this())?;
        let unwritable = match own.state() {
            State::Unreachable(err) => {
                return Err(crate::failure(format!("can't reach `{id}`"), &err));
            }
            State::Empty => Some(Failure::new(format!(
                "this device has no repository in `{id}` yet; `sietch dest init {id}` makes one"
            ))),
            State::Ready => None,
        };
        let listed = place
            .list_records()
            .map_err(|err| crate::failure(format!("can't list the records in `{id}`"), &err))?;
        Ok((place, unwritable, listed))
    }

    /// Every device whose records count, as this device knows now.
    fn trusted(&self) -> Result<BTreeMap<DeviceId, Trusted>, SharedError> {
        Ok(sietch_catalog::trust(
            self.this(),
            self.access.key.public_keys(),
            &self.shared.pins()?,
            &self.shared.peers()?,
        ))
    }

    /// Reads every trusted device's new records, again while that makes
    /// more devices trusted.
    fn read_all(&mut self, reached: &[Reached]) {
        let mut read = HashSet::new();
        loop {
            let trusted = match self.trusted() {
                Ok(trusted) => trusted,
                Err(err) => {
                    eprintln!("{}", shared_failed(&err).one_line());
                    return;
                }
            };
            let mut more = false;
            for place in reached {
                for (device, records) in &place.listed {
                    let sync = match trusted.get(device) {
                        Some(trusted) => {
                            if !read.insert((place.at, device.clone())) {
                                continue;
                            }
                            more = true;
                            self.read_device(place, device, records, trusted)
                        }
                        None => DeviceSync {
                            device: device.clone(),
                            position: None,
                            applied: 0,
                            problem: None,
                            ignored: Some(if records.join {
                                "it is waiting to pair with a device".to_owned()
                            } else {
                                "it isn't paired with this device".to_owned()
                            }),
                        },
                    };
                    self.syncs.insert((place.at, device.clone()), sync);
                }
            }
            if !more {
                return;
            }
        }
    }

    /// The key `device`'s records in a destination are encrypted with:
    /// derived from its repository, which this device opens with its own
    /// password or the read key `device` gave it.
    fn record_key(&mut self, place: &Reached, device: &DeviceId) -> Result<RecordKey, String> {
        let repository =
            access::repository(&place.id, &place.place, device).map_err(|f| f.one_line())?;
        let location = repository.location();
        let cached = (place.id.clone(), device.clone());
        if let Some((known, key)) = self.cache.keys.get(&cached)
            && *known == location
        {
            return Ok(key.clone());
        }
        let password = self
            .access
            .password(&place.id, &place.config, &place.place, device)
            .map_err(|f| f.one_line())?;
        let repo = repository.open(password.expose_secret()).map_err(|err| {
            crate::failure(access::open_failed(&place.id, device, self.this()), &err).one_line()
        })?;
        let key = RecordKey::derive(&repo.master_key());
        self.cache.keys.insert(cached, (location, key.clone()));
        Ok(key)
    }

    /// Applies `device`'s records that come after what this device has.
    fn read_device(
        &mut self,
        place: &Reached,
        device: &DeviceId,
        records: &DeviceRecords,
        trusted: &Trusted,
    ) -> DeviceSync {
        let mut sync = DeviceSync {
            device: device.clone(),
            position: None,
            applied: 0,
            problem: None,
            ignored: None,
        };
        let counted;
        let records = match trusted.until {
            Some(until) => {
                if records.records.range(until + 1..).next().is_some() {
                    sync.ignored = Some(format!(
                        "it was removed by {}: its records after {until} don't count",
                        names(&trusted.removed_by)
                    ));
                }
                counted = DeviceRecords {
                    records: records
                        .records
                        .range(..=until)
                        .map(|(s, k)| (*s, *k))
                        .collect(),
                    ..records.clone()
                };
                &counted
            }
            None => records,
        };
        if let Err(problem) = self.apply_new(place, device, records, trusted.keys) {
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
    /// `keys`. Returns how many.
    fn apply_new(
        &mut self,
        place: &Reached,
        device: &DeviceId,
        records: &DeviceRecords,
        keys: PublicKeys,
    ) -> Result<u64, String> {
        let at = self
            .shared
            .position(device)
            .map_err(|e| e.to_string())?
            .map(|p| p.sequence);
        if records.records.is_empty() {
            // Only its keys so far.
            return Ok(0);
        }
        let checkpoint = records.latest_checkpoint();
        let mut next = match at {
            Some(at) if records.records.contains_key(&(at + 1)) => at + 1,
            // Behind, and the next record is gone: a later checkpoint has
            // everything.
            Some(at) => match checkpoint {
                Some(checkpoint) if checkpoint > at => checkpoint,
                _ => return Self::missing(records, at + 1).map(|()| 0),
            },
            None => match checkpoint {
                Some(checkpoint) => checkpoint,
                None => return Err("there is no checkpoint to start from".to_owned()),
            },
        };
        if !records.records.contains_key(&next) {
            return Ok(0);
        }
        let key = self.record_key(place, device)?;
        let mut applied = 0;
        while let Some(&kind) = records.records.get(&next) {
            let bytes = place
                .place
                .read_record(device, next, kind)
                .map_err(|err| format!("record {next} can't be read: {err}"))?;
            let (header, body) = sietch_catalog::open(&bytes, &key, &keys.signing)
                .map_err(|err| format!("record {next} is refused: {err}"))?;
            header
                .expect(device, next, kind)
                .map_err(|err| format!("record {next} is refused: {err}"))?;
            self.shared
                .apply(&header, &body)
                .map_err(|err| format!("record {next} is refused: {err}"))?;
            applied += 1;
            next += 1;
        }
        Self::missing(records, next).map(|()| applied)
    }

    /// Fails if there are records after `next`, which is missing.
    fn missing(records: &DeviceRecords, next: u64) -> Result<(), String> {
        match records.records.range(next..).next() {
            Some((found, _)) => Err(format!("record {next} is missing (found {found})")),
            None => Ok(()),
        }
    }

    /// Lists each device that joined with one of this device's invites as
    /// a peer, once its proof holds. Returns whether one did.
    fn admit_joiners(&mut self, reached: &[Reached]) -> bool {
        let invited = match self.shared.invited() {
            Ok(invited) => invited,
            Err(err) => {
                eprintln!("{}", shared_failed(&err).one_line());
                return false;
            }
        };
        let mut admitted = false;
        for device in invited {
            let Some(place) = reached.iter().find(|place| {
                place
                    .listed
                    .get(&device)
                    .is_some_and(|records| records.join && records.public_key)
            }) else {
                continue;
            };
            match self.admit(&place.place, &device) {
                Ok(()) => admitted = true,
                Err(problem) => {
                    let sync = DeviceSync {
                        device: device.clone(),
                        position: None,
                        applied: 0,
                        problem: Some(problem),
                        ignored: None,
                    };
                    self.syncs.insert((place.at, device), sync);
                }
            }
        }
        admitted
    }

    fn admit(&mut self, place: &Destination, device: &DeviceId) -> Result<(), String> {
        let Some(secret) = self.shared.invite(device).map_err(|e| e.to_string())? else {
            return Ok(());
        };
        let keys = place
            .read_public_key(device)
            .map_err(|err| format!("its keys can't be read: {err}"))
            .and_then(|text| {
                PublicKeys::from_file(&text).map_err(|err| format!("its keys: {err}"))
            })?;
        let proof = place
            .read_join(device)
            .map_err(|err| format!("its join proof can't be read: {err}"))
            .and_then(|text| {
                sietch_catalog::parse_join_file(&text)
                    .map_err(|err| format!("its join proof: {err}"))
            })?;
        if !sietch_catalog::join_proof_holds(&secret, device.as_str(), &keys, &proof) {
            return Err(
                "it tried to pair, but not with the invite this device made for it".to_owned(),
            );
        }
        let now = self.now;
        self.shared
            .commit(now, |writer| writer.add_peer(device, keys, now))
            .map_err(|err| err.to_string())?;
        self.shared
            .remove_invite(device)
            .map_err(|err| err.to_string())?;
        eprintln!("device `{device}` paired with this device");
        Ok(())
    }

    /// Lists the device this one joined through, now that it can write
    /// records. Returns whether there was one.
    fn list_pinned(&mut self) -> bool {
        let pins = match self.shared.pins() {
            Ok(pins) => pins,
            Err(err) => {
                eprintln!("{}", shared_failed(&err).one_line());
                return false;
            }
        };
        let now = self.now;
        for (device, keys) in &pins {
            let listed = self
                .shared
                .commit(now, |writer| writer.add_peer(device, *keys, now))
                .and_then(|_| self.shared.remove_pin(device));
            if let Err(err) = listed {
                eprintln!("{}", shared_failed(&err).one_line());
            }
        }
        !pins.is_empty()
    }

    /// Stops publishing the join proof once a trusted device lists this
    /// one.
    fn joined(&mut self) -> Result<(), Failure> {
        let failed = |err: SharedError| shared_failed(&err);
        if self.shared.join_proof().map_err(failed)?.is_none() {
            return Ok(());
        }
        let own = self.access.key.public_keys();
        let trusted = self.trusted().map_err(failed)?;
        let listed = self.shared.peers().map_err(failed)?.iter().any(|peer| {
            &peer.device == self.this()
                && peer.keys == own
                && peer.removed.is_none()
                && &peer.by != self.this()
                && trusted.contains_key(&peer.by)
        });
        if listed {
            self.shared.set_join_proof(None).map_err(failed)?;
        }
        Ok(())
    }

    /// Says this device is still running, when it hasn't said anything
    /// for a while.
    fn heartbeat(&mut self) -> Result<(), SharedError> {
        let this = self.this().clone();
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

    /// Writes this device's public keys, its join proof while it joins,
    /// and its unpublished records; returns how many records.
    fn publish(&mut self, place: &Reached) -> Result<u64, Failure> {
        let device = self.this().clone();
        let id = &place.id;
        let there = place.listed.get(&device);
        let write_failed = |err: &dyn std::error::Error| {
            crate::failure(format!("can't write records to `{id}`"), err)
        };
        if self
            .shared
            .position(&device)
            .map_err(|e| shared_failed(&e))?
            .is_none()
        {
            return Ok(0);
        }
        let keys = self.access.key.public_keys();
        let published = there
            .filter(|there| there.public_key)
            .and_then(|_| place.place.read_public_key(&device).ok());
        if published.as_deref() != Some(keys.to_file().as_str()) {
            place
                .place
                .write_public_key(&device, &keys.to_file())
                .map_err(|err| write_failed(&err))?;
        }
        if let Some(proof) = self.shared.join_proof().map_err(|e| shared_failed(&e))? {
            place
                .place
                .write_join(&device, &sietch_catalog::join_file(&proof))
                .map_err(|err| write_failed(&err))?;
        }
        if let Some(problem) = &place.unwritable {
            return Err(problem.clone());
        }
        let key = self.record_key(place, &device).map_err(Failure::new)?;
        let mut published = 0;
        for record in self.shared.outbox(0).map_err(|e| shared_failed(&e))? {
            let sequence = record.header.sequence;
            let done = (device.clone(), id.clone(), sequence);
            if self.cache.published.contains(&done) {
                continue;
            }
            if let Some(&kind) = there.and_then(|there| there.records.get(&sequence)) {
                let same = place
                    .place
                    .read_record(&device, sequence, kind)
                    .ok()
                    .and_then(|bytes| sietch_catalog::open(&bytes, &key, &keys.signing).ok())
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
                let sealed = sietch_catalog::seal(
                    &record.header,
                    &record.body,
                    &key,
                    self.access.key,
                    nonce,
                );
                place
                    .place
                    .write_record(&device, sequence, record.header.kind, &sealed)
                    .map_err(|err| write_failed(&err))?;
                published += 1;
            }
            self.cache.published.insert(done);
        }
        Ok(published)
    }

    /// Gives every trusted device a read key to this device's repository
    /// in a destination, and takes them back from devices that were
    /// removed or are no longer trusted.
    fn give_read_keys(
        &mut self,
        place: &Reached,
        trusted: &BTreeMap<DeviceId, Trusted>,
    ) -> Result<(), Failure> {
        if place.unwritable.is_some() {
            return Ok(());
        }
        let this = self.this().clone();
        let id = &place.id;
        let given = place
            .listed
            .get(&this)
            .map(|records| records.readers.clone())
            .unwrap_or_default();
        let readers: BTreeMap<&DeviceId, &Trusted> = trusted
            .iter()
            .filter(|(device, trusted)| **device != this && trusted.until.is_none())
            .collect();
        let failed = |err: &dyn std::error::Error| {
            crate::failure(format!("can't change the read keys in `{id}`"), err)
        };
        let own = access::repository(id, &place.place, &this)?;
        let mut repo = None;
        for (reader, trusted) in &readers {
            if given.contains(*reader) {
                continue;
            }
            let repo = match &mut repo {
                Some(repo) => repo,
                None => repo.insert(self.access.open(id, &place.config, None)?),
            };
            let mut password = [0_u8; 32];
            let mut ephemeral = [0_u8; 32];
            let mut nonce = [0_u8; 24];
            for bytes in [&mut password[..], &mut ephemeral[..], &mut nonce[..]] {
                getrandom::fill(bytes)
                    .map_err(|err| Failure::new(format!("can't make a read key: {err}")))?;
            }
            let password = hex::encode(password);
            // A key file left from before, without its sealed password,
            // opens nothing anyone has: it goes.
            own.remove_reader_keys(reader).map_err(|err| failed(&err))?;
            repo.add_reader_key(reader, &password)
                .map_err(|err| failed(&err))?;
            let sealed = sietch_catalog::seal_to(
                trusted.keys.encryption,
                ephemeral,
                nonce,
                &sietch_catalog::read_key_context(this.as_str(), reader.as_str()),
                password.as_bytes(),
            );
            place
                .place
                .write_reader(&this, reader, &sealed)
                .map_err(|err| failed(&err))?;
            self.cache.unkeyed.remove(&(id.clone(), (*reader).clone()));
            eprintln!("gave `{reader}` a key to this device's repository in `{id}`");
        }
        let removed = trusted
            .iter()
            .filter(|(_, trusted)| trusted.until.is_some())
            .map(|(device, _)| device);
        let unwanted: Vec<DeviceId> = given
            .iter()
            .filter(|reader| !readers.contains_key(reader))
            .chain(removed)
            .filter(|reader| **reader != this)
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        for reader in unwanted {
            let done = (id.clone(), reader.clone());
            if self.cache.unkeyed.contains(&done) && !given.contains(&reader) {
                continue;
            }
            let keys = own
                .remove_reader_keys(&reader)
                .map_err(|err| failed(&err))?;
            place
                .place
                .remove_reader(&this, &reader)
                .map_err(|err| failed(&err))?;
            if keys > 0 || given.contains(&reader) {
                eprintln!("took `{reader}`'s key to this device's repository in `{id}` back");
            }
            self.cache.unkeyed.insert(done);
        }
        Ok(())
    }
}

/// `a`, `a` and `b`, `a`, `b` and `c`.
fn names(devices: &[DeviceId]) -> String {
    let quoted: Vec<String> = devices.iter().map(|d| format!("`{d}`")).collect();
    match quoted.split_last() {
        None => "another device".to_owned(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}
