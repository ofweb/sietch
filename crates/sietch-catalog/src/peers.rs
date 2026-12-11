//! Which devices' records count, from the peers each device lists
//! ([ADR 0011](../../.workflow/decisions/adr/0011-devices-and-read-keys.md)).
//!
//! There is no administrator: every device is its own. A device trusts
//! itself, the devices it paired with, and the devices those list, and so
//! on. A removal by any trusted device holds, so a lost laptop can be
//! removed from whichever device is at hand, and a removed device vouches
//! for nobody.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use sietch_types::{DeviceId, UnixTime};

use crate::PublicKeys;

/// A device another lists as paired with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    /// The device that lists it.
    pub by: DeviceId,
    pub device: DeviceId,
    pub keys: PublicKeys,
    pub added_at: UnixTime,
    pub removed: Option<Removed>,
}

/// When a device was removed, and its last record that still counts: the
/// last one the device that removed it had read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Removed {
    pub at: UnixTime,
    pub after: u64,
}

/// A device whose records count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trusted {
    pub keys: PublicKeys,
    /// Who vouched for it: the device itself for this one, else the first
    /// trusted device found listing it.
    pub via: DeviceId,
    /// Set once it's removed: its records after this don't count.
    pub until: Option<u64>,
    /// The devices that removed it.
    pub removed_by: Vec<DeviceId>,
}

/// Every device whose records count, from this device's own keys, the
/// devices it pinned (paired with before it could list them), and the
/// peers every device lists.
///
/// Keys are found nearest first: a device's own listing or pin beats a
/// device it trusts, so a further listing can't swap in another key.
pub fn trust(
    this: &DeviceId,
    own: PublicKeys,
    pinned: &[(DeviceId, PublicKeys)],
    peers: &[Peer],
) -> BTreeMap<DeviceId, Trusted> {
    // Removals first, by any device reachable at all.
    let everyone = reach(this, own, pinned, peers, &BTreeSet::new());
    // With each removal, the keys the nearest remover listed it with: a
    // device only this one listed is reached through no other listing.
    let mut removed: BTreeMap<&DeviceId, (u64, Vec<DeviceId>, PublicKeys)> = BTreeMap::new();
    let mut peers_by_distance: Vec<&Peer> = peers.iter().collect();
    peers_by_distance.sort_by_key(|peer| &peer.by != this);
    for peer in peers_by_distance {
        let Some(removal) = peer.removed else {
            continue;
        };
        if &peer.device == this || !everyone.contains_key(&peer.by) {
            continue;
        }
        let entry = removed
            .entry(&peer.device)
            .or_insert((removal.after, Vec::new(), peer.keys));
        entry.0 = entry.0.min(removal.after);
        entry.1.push(peer.by.clone());
    }
    let out: BTreeSet<DeviceId> = removed.keys().map(|device| (*device).clone()).collect();
    // Then trust again, with removed devices vouching for nobody.
    let mut trusted = reach(this, own, pinned, peers, &out);
    for (device, (until, mut by, keys)) in removed {
        // A removed device keeps the keys it was trusted with, so its
        // records up to the removal still read.
        let found = trusted
            .get(device)
            .or_else(|| everyone.get(device))
            .cloned()
            .unwrap_or_else(|| Trusted {
                keys,
                via: by[0].clone(),
                until: None,
                removed_by: Vec::new(),
            });
        by.sort();
        by.dedup();
        trusted.insert(
            device.clone(),
            Trusted {
                until: Some(until),
                removed_by: by,
                ..found
            },
        );
    }
    trusted
}

/// Breadth first from this device: everyone listed, as not removed, by a
/// device reached and not in `out`.
fn reach(
    this: &DeviceId,
    own: PublicKeys,
    pinned: &[(DeviceId, PublicKeys)],
    peers: &[Peer],
    out: &BTreeSet<DeviceId>,
) -> BTreeMap<DeviceId, Trusted> {
    let mut found = BTreeMap::new();
    let mut queue = VecDeque::new();
    let add = |found: &mut BTreeMap<DeviceId, Trusted>,
               queue: &mut VecDeque<DeviceId>,
               device: &DeviceId,
               keys: PublicKeys,
               via: &DeviceId| {
        if found.contains_key(device) {
            return;
        }
        found.insert(
            device.clone(),
            Trusted {
                keys,
                via: via.clone(),
                until: None,
                removed_by: Vec::new(),
            },
        );
        queue.push_back(device.clone());
    };
    add(&mut found, &mut queue, this, own, this);
    let mut pinned: Vec<_> = pinned.iter().collect();
    pinned.sort_by(|a, b| a.0.cmp(&b.0));
    for (device, keys) in pinned {
        add(&mut found, &mut queue, device, *keys, this);
    }
    let mut sorted: Vec<&Peer> = peers.iter().filter(|peer| peer.removed.is_none()).collect();
    sorted.sort_by(|a, b| (&a.by, &a.device).cmp(&(&b.by, &b.device)));
    while let Some(voucher) = queue.pop_front() {
        if out.contains(&voucher) {
            continue;
        }
        for peer in sorted.iter().filter(|peer| peer.by == voucher) {
            add(&mut found, &mut queue, &peer.device, peer.keys, &voucher);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DeviceKey;

    fn id(name: &str) -> DeviceId {
        DeviceId::new(name).unwrap()
    }

    fn keys(seed: u8) -> PublicKeys {
        DeviceKey::from_seed([seed; 32]).public_keys()
    }

    fn lists(by: &str, device: &str, seed: u8) -> Peer {
        Peer {
            by: id(by),
            device: id(device),
            keys: keys(seed),
            added_at: UnixTime::from_secs(10),
            removed: None,
        }
    }

    fn removes(by: &str, device: &str, seed: u8, after: u64) -> Peer {
        Peer {
            removed: Some(Removed {
                at: UnixTime::from_secs(20),
                after,
            }),
            ..lists(by, device, seed)
        }
    }

    #[test]
    fn a_new_device_trusts_itself_and_who_it_paired_with() {
        let alone = trust(&id("laptop"), keys(1), &[], &[]);
        assert_eq!(alone.len(), 1);
        assert_eq!(alone[&id("laptop")].keys, keys(1));

        // Joined through the desk: pinned before it lists anyone.
        let joined = trust(&id("laptop"), keys(1), &[(id("desk"), keys(2))], &[]);
        assert_eq!(joined[&id("desk")].keys, keys(2));
        assert_eq!(joined[&id("desk")].via, id("laptop"));
    }

    #[test]
    fn trust_follows_the_devices_trusted_devices_list() {
        let peers = [
            lists("laptop", "desk", 2),
            lists("desk", "laptop", 1),
            lists("desk", "phone", 3),
            // Listed by a device nobody trusts.
            lists("intruder", "evil", 9),
            lists("phone", "tablet", 4),
        ];
        let trusted = trust(&id("laptop"), keys(1), &[], &peers);
        assert_eq!(
            trusted.keys().map(DeviceId::as_str).collect::<Vec<_>>(),
            ["desk", "laptop", "phone", "tablet"]
        );
        assert_eq!(trusted[&id("phone")].via, id("desk"));
        assert_eq!(trusted[&id("tablet")].via, id("phone"));
        assert!(trusted.values().all(|t| t.until.is_none()));
    }

    #[test]
    fn the_nearest_listing_decides_a_devices_keys() {
        // The desk lists another key for the phone than this device does,
        // and another for this device itself: neither counts.
        let peers = [
            lists("laptop", "desk", 2),
            lists("laptop", "phone", 3),
            lists("desk", "phone", 8),
            lists("desk", "laptop", 7),
        ];
        let trusted = trust(&id("laptop"), keys(1), &[], &peers);
        assert_eq!(trusted[&id("phone")].keys, keys(3));
        assert_eq!(trusted[&id("laptop")].keys, keys(1));
    }

    #[test]
    fn a_removal_by_any_trusted_device_holds() {
        // The laptop was stolen; the desk removed it after reading its
        // record 7. The phone still lists it.
        let peers = [
            lists("phone", "desk", 2),
            lists("phone", "laptop", 1),
            lists("desk", "phone", 3),
            removes("desk", "laptop", 1, 7),
            lists("laptop", "desk", 2),
            // What the thief added before the removal reached anyone.
            lists("laptop", "evil", 9),
        ];
        let trusted = trust(&id("phone"), keys(3), &[], &peers);
        let laptop = &trusted[&id("laptop")];
        assert_eq!(laptop.until, Some(7));
        assert_eq!(laptop.removed_by, [id("desk")]);
        assert_eq!(laptop.keys, keys(1));
        // A removed device vouches for nobody.
        assert!(!trusted.contains_key(&id("evil")));
        assert_eq!(trusted[&id("desk")].until, None);
    }

    #[test]
    fn the_earliest_removal_counts_and_a_device_never_removes_itself() {
        let peers = [
            lists("desk", "laptop", 1),
            lists("desk", "phone", 3),
            removes("desk", "laptop", 1, 9),
            removes("phone", "laptop", 1, 4),
            // The stolen laptop tries to remove the desk.
            removes("laptop", "desk", 2, 12),
        ];
        let on_desk = trust(&id("desk"), keys(2), &[], &peers);
        assert_eq!(on_desk[&id("laptop")].until, Some(4));
        assert_eq!(on_desk[&id("laptop")].removed_by, [id("desk"), id("phone")]);
        assert_eq!(on_desk[&id("desk")].until, None);
        // On a third device both look removed: each removed the other.
        // The person removes the right one again from a device they trust.
        let on_tablet = trust(&id("tablet"), keys(4), &[(id("desk"), keys(2))], &peers);
        assert_eq!(on_tablet[&id("laptop")].until, Some(4));
        assert_eq!(on_tablet[&id("desk")].until, Some(12));
    }

    #[test]
    fn a_removal_by_a_stranger_means_nothing() {
        let peers = [
            lists("laptop", "desk", 2),
            removes("intruder", "desk", 2, 0),
        ];
        let trusted = trust(&id("laptop"), keys(1), &[], &peers);
        assert_eq!(trusted[&id("desk")].until, None);
    }

    #[test]
    fn a_device_only_this_one_listed_keeps_its_records_up_to_its_removal() {
        let peers = [removes("laptop", "desk", 2, 7)];
        let trusted = trust(&id("laptop"), keys(1), &[], &peers);
        let desk = &trusted[&id("desk")];
        assert_eq!(desk.keys, keys(2));
        assert_eq!(desk.until, Some(7));
        assert_eq!(desk.removed_by, [id("laptop")]);
    }
}
