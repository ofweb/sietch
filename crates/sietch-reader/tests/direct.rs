use secrecy::SecretString;
use sietch_catalog::{DeviceKey, RecordKey, read_key_context, seal_to};
use sietch_reader::{Enrollment, Error, Reader};
use sietch_repo::{
    BackupRequest, Destination, DriveStorage, Progress, Storage, StoragePath,
    fake_gdrive::FakeDrive,
};
use sietch_store::{NewRun, Shared};
use sietch_types::{DestinationId, DeviceId, PlanId, UnixTime};
use std::sync::Arc;

// A small, self-contained one-page PDF with a real cross-reference table.
fn pdf(text: &str) -> Vec<u8> {
    use std::fmt::Write;
    let stream = format!("BT /F1 14 Tf 40 170 Td ({text}) Tj ET\n");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 360 240] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".to_owned(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
        format!("<< /Length {} >>\nstream\n{stream}endstream", stream.len()),
    ];
    let mut doc = "%PDF-1.4\n".to_owned();
    let mut xref = "xref\n0 6\n0000000000 65535 f \n".to_owned();
    for (index, object) in objects.iter().enumerate() {
        writeln!(xref, "{:010} 00000 n ", doc.len()).unwrap();
        writeln!(doc, "{} 0 obj\n{object}\nendobj", index + 1).unwrap();
    }
    let start = doc.len();
    writeln!(
        doc,
        "{xref}trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF"
    )
    .unwrap();
    doc.into_bytes()
}

#[test]
fn cold_reader_opens_two_versions_and_loses_access_on_revocation() {
    let drive = FakeDrive::start();
    let owner = DeviceId::new("laptop").unwrap();
    let phone = DeviceId::new("phone").unwrap();
    let destination = DestinationId::new("cloud").unwrap();
    let phone_key = DeviceKey::from_seed([42; 32]);
    let path;
    let signing;
    let originals = [pdf("First itinerary"), pdf("Revised itinerary for Sunday")];
    {
        let laptop_key = DeviceKey::from_seed([11; 32]);
        signing = laptop_key.public();
        let cloud = Destination::new(Arc::new(DriveStorage::new(drive.settings("household"))));
        let repository = cloud.device(&owner).unwrap();
        let repo = repository.init("owner fixture", None).unwrap();
        let key = RecordKey::derive(&repo.master_key());
        repo.add_reader_key(&phone, "reader fixture").unwrap();
        let sealed = seal_to(
            phone_key.encryption(),
            [9; 32],
            [8; 24],
            &read_key_context(owner.as_str(), phone.as_str()),
            b"reader fixture",
        );
        cloud.write_reader(&owner, &phone, &sealed).unwrap();
        let files = tempfile::tempdir().unwrap();
        path = files.path().join("trip.pdf").to_str().unwrap().to_owned();
        let plan = PlanId::new("documents").unwrap();
        let mut db = Shared::open_in_memory(owner.clone(), "test").unwrap();
        db.start_new_device().unwrap();
        for (i, bytes) in originals.iter().enumerate() {
            std::fs::write(&path, bytes).unwrap();
            let now = UnixTime::from_secs(1700000000 + i as i64);
            let request = BackupRequest {
                plan: plan.clone(),
                roots: vec![path.clone()],
                paths: vec![path.clone()],
                time: Some(now),
                host: Some(owner.to_string()),
            };
            let (summary, repo) = repository
                .open("owner fixture")
                .unwrap()
                .backup_keeping(&request, &Arc::new(Progress::default()))
                .unwrap();
            let listed = repo.listing(&summary.snapshot).unwrap();
            let changes = sietch_catalog::diff(db.current_versions(&plan).unwrap(), listed);
            let run = NewRun {
                plan: plan.clone(),
                destination: destination.clone(),
                snapshot: summary.snapshot,
                started_at: now,
                finished_at: now,
                partial: false,
            };
            db.commit(now, |writer| writer.add_run(&run, &changes))
                .unwrap();
        }
        for item in db.outbox(1).unwrap() {
            let seq = item.header.sequence;
            let data = sietch_catalog::seal(
                &item.header,
                &item.body,
                &key,
                &laptop_key,
                [seq as u8; sietch_catalog::NONCE_LEN],
            );
            cloud
                .write_record(&owner, seq, item.header.kind, &data)
                .unwrap();
        }
    }
    assert!(!std::path::Path::new(&path).exists());
    let grant = || Enrollment {
        owner: owner.clone(),
        reader: phone.clone(),
        destination: destination.clone(),
        signing,
    };
    let storage = || Arc::new(DriveStorage::new(drive.reader_settings("household")));
    let unlock = |sealed: &[u8], context: &[u8]| {
        Some(SecretString::from(
            String::from_utf8(phone_key.unseal(sealed, context).ok()?).ok()?,
        ))
    };
    let reader = Reader::refresh(grant(), storage(), 0, unlock).unwrap();
    assert_eq!(reader.sequence(), 2);
    let versions = reader.versions(&path).unwrap();
    assert_eq!(versions.len(), 2);
    let folder = path.rsplit_once('/').unwrap().0;
    assert_eq!(reader.list(folder).unwrap()[0].path, path);
    for (version, original) in versions.iter().zip(originals) {
        let mut out = Vec::new();
        reader
            .open(&path, version.since_run, &mut out, unlock)
            .unwrap();
        assert_eq!(out, original);
    }
    assert!(matches!(
        reader.open(&path, 99, Vec::new(), unlock),
        Err(Error::Unavailable)
    ));
    assert!(matches!(
        Reader::refresh(grant(), storage(), 3, unlock),
        Err(Error::Incomplete)
    ));
    let mut untrusted = grant();
    untrusted.signing = DeviceKey::from_seed([33; 32]).public();
    assert!(matches!(
        Reader::refresh(untrusted, storage(), 0, unlock),
        Err(Error::Record(_))
    ));
    let config = StoragePath::new("laptop/config").unwrap();
    assert!(storage().write(&config, &mut &b"changed"[..]).is_err());
    assert!(storage().remove(&config).is_err());
    // A pruned version must never silently open a different snapshot.
    let owner_storage = DriveStorage::new(drive.settings("household"));
    let pruned = versions.iter().find(|v| v.since_run == 2).unwrap();
    let snapshot = owner_storage
        .list(&StoragePath::new("laptop/snapshots").unwrap())
        .unwrap()
        .into_iter()
        .find(|entry| {
            entry
                .path
                .to_string()
                .starts_with(&format!("laptop/snapshots/{}", pruned.snapshot))
        })
        .unwrap();
    owner_storage.remove(&snapshot.path).unwrap();
    let mut missing = Vec::new();
    assert!(reader.open(&path, 2, &mut missing, unlock).is_err());
    assert!(missing.is_empty());
    reader.open(&path, 1, Vec::new(), unlock).unwrap();

    drive.revoke_reader();
    assert!(reader.open(&path, 1, Vec::new(), unlock).is_err());
    assert!(Reader::refresh(grant(), storage(), 0, unlock).is_err());
    assert!(
        DriveStorage::new(drive.settings("household"))
            .read(&config, None)
            .is_ok()
    );
}
