//! Reading every device's records from the destinations and writing this
//! device's: the work behind `sietch sync`, done off the core.
//!
//! Each destination is read before it is written: what other devices wrote
//! is applied in order, starting from the latest checkpoint for a device
//! not seen before. Then the records this device has made since its last
//! checkpoint go to each destination that doesn't have them yet. A record
//! is never overwritten; one that is there already must be the same.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use sietch_catalog::{DeviceKey, NONCE_LEN, PublicKey, RecordKey};
use sietch_config::DestinationConfig;
use sietch_proto::{DestinationSync, DeviceSync, Failure};
use sietch_repo::{Destination, DeviceRecords, State};
use sietch_secrets::Resolver;
use sietch_store::{Shared, SharedError};
use sietch_types::{DestinationId, DeviceId};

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
    pub data_dir: PathBuf,
    pub home: String,
    pub destinations: Vec<(DestinationId, DestinationConfig)>,
    pub secrets: Arc<Resolver>,
    pub cache: RecordsCache,
}

pub struct RecordsReport {
    pub destinations: Vec<DestinationSync>,
    pub cache: RecordsCache,
}

fn shared_failed(err: &SharedError) -> Failure {
    crate::failure("the shared database failed", err)
}

/// Reads and writes records in every destination.
pub fn run(pass: RecordsPass) -> RecordsReport {
    let RecordsPass {
        device,
        key,
        data_dir,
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
            };
        }
    };
    let mut pass = Pass {
        shared: &mut shared,
        key: &key,
        home: &home,
        secrets: &secrets,
        cache: &mut cache,
        reached: false,
    };
    let mut results = Vec::new();
    for (id, config) in destinations {
        let mut sync = DestinationSync {
            destination: id.clone(),
            published: 0,
            devices: Vec::new(),
            problem: None,
        };
        if let Err(failure) = pass.destination(&id, &config, &mut sync) {
            sync.problem = Some(failure);
        }
        results.push(sync);
    }
    // A device none of whose reachable destinations know it is a new one.
    // Without any destination to look in, it waits: its records may be in
    // one that is unplugged.
    let reached = pass.reached;
    let own = shared.position(&device);
    if reached
        && matches!(own, Ok(None))
        && let Err(err) = shared.start_new_device()
    {
        eprintln!("{}", shared_failed(&err).one_line());
    }
    RecordsReport {
        destinations: results,
        cache,
    }
}

struct Pass<'a> {
    shared: &'a mut Shared,
    key: &'a DeviceKey,
    home: &'a str,
    secrets: &'a Resolver,
    cache: &'a mut RecordsCache,
    /// Some destination's records could be listed.
    reached: bool,
}

impl Pass<'_> {
    fn destination(
        &mut self,
        id: &DestinationId,
        config: &DestinationConfig,
        sync: &mut DestinationSync,
    ) -> Result<(), Failure> {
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
        self.reached = true;
        for (device, records) in &listed {
            sync.devices
                .push(self.read_device(&dest, &key, device, records));
        }
        let own = self.shared.device().clone();
        sync.published = self.publish(id, &dest, &key, listed.get(&own))?;
        Ok(())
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

    /// The key `device`'s records must be signed with: this device's own,
    /// or the one the device published, trusted the first time it's seen.
    fn public_key(
        &self,
        dest: &Destination,
        device: &DeviceId,
        records: &DeviceRecords,
    ) -> Result<PublicKey, String> {
        if device == self.shared.device() {
            return Ok(self.key.public());
        }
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
        };
        if let Err(problem) = self.apply_new(dest, key, device, records, &mut sync) {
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

    fn apply_new(
        &mut self,
        dest: &Destination,
        key: &RecordKey,
        device: &DeviceId,
        records: &DeviceRecords,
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
        let public = self.public_key(dest, device, records)?;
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
}
