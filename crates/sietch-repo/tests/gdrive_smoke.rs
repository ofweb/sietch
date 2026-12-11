//! A smoke test against real Google Drive. It runs when a sign-in is
//! configured, and is skipped otherwise:
//!
//! ```text
//! SIETCH_GDRIVE_CLIENT_ID=… SIETCH_GDRIVE_CLIENT_SECRET=… SIETCH_GDRIVE_TOKEN=… \
//!     cargo test -p sietch-repo --test gdrive_smoke
//! ```
//!
//! The token is a refresh token from `sietch dest sign-in`. The test works
//! in a folder of its own, which it moves to the trash at the end.

use std::io::Read as _;

use sietch_repo::{DriveEndpoints, DriveSettings, DriveStorage, Storage, StoragePath};

#[test]
fn real_drive_round_trip() {
    let var = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let (Some(client_id), Some(client_secret), Some(refresh_token)) = (
        var("SIETCH_GDRIVE_CLIENT_ID"),
        var("SIETCH_GDRIVE_CLIENT_SECRET"),
        var("SIETCH_GDRIVE_TOKEN"),
    ) else {
        eprintln!("skipping: no SIETCH_GDRIVE_CLIENT_ID, _CLIENT_SECRET and _TOKEN");
        return;
    };
    let mut nonce = [0_u8; 6];
    getrandom::fill(&mut nonce).unwrap();
    let folder = format!("sietch-smoke-{}", hex(&nonce));
    let storage = DriveStorage::new(DriveSettings {
        folder,
        client_id,
        client_secret: secrecy::SecretString::from(client_secret),
        refresh_token: secrecy::SecretString::from(refresh_token),
        endpoints: DriveEndpoints::google(),
    });
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        storage.create().unwrap();
        storage.info().unwrap();
        let path = StoragePath::new("data/ab/abcdef").unwrap();
        let data: Vec<u8> = (0..300_000_u32).map(|i| (i % 253) as u8).collect();
        storage.write(&path, &mut data.as_slice()).unwrap();
        let mut back = Vec::new();
        storage
            .read(&path, None)
            .unwrap()
            .read_to_end(&mut back)
            .unwrap();
        assert_eq!(back, data);
        let mut part = Vec::new();
        storage
            .read(&path, Some(10..20))
            .unwrap()
            .read_to_end(&mut part)
            .unwrap();
        assert_eq!(part, data[10..20]);
        let listed = storage.list(&StoragePath::ROOT).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].size, data.len() as u64);
        storage.remove(&path).unwrap();
        assert!(storage.list(&StoragePath::ROOT).unwrap().is_empty());
    }));
    storage.trash_folder().unwrap();
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
