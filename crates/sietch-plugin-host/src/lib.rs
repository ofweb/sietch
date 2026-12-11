//! Sandboxed WASM plugin host, third-party installer, and `Storage` adapter
//! (B-0004 / ADR-0008).
//!
//! Zero `unsafe` code: runs every plugin inside `wasmtime` with memory and
//! fuel limits, enforces [`sietch_plugin::CapabilityPolicy`] before every
//! host call, and captures redacted [`sietch_proto::DebugEntry`] logs
//! automatically.

#[cfg(any(test, feature = "fake-b2"))]
pub mod fake_b2;
pub mod installer;
pub mod runtime;
pub mod shipped;
pub mod storage;

pub use installer::{
    InstallError, InstalledPlugin, PluginSourceMeta, UpdateOutcome, install_plugin, list_installed,
    load_installed, load_pending, promote_pending, remove_installed, update_installed,
};
pub use runtime::{
    CallOutcome, ExecutionLimits, HostError, PluginHost, SecretLookup, scrub_secrets,
};
pub use shipped::{ShippedPlugin, shipped_plugin, shipped_plugins};
pub use storage::WasmStorage;

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::io::Read as _;
    use std::sync::{Arc, Mutex};

    use secrecy::SecretString;
    use sietch_plugin::{
        Capabilities, CapabilityPolicy, CapabilityRequest, PluginCall, PluginReply,
    };
    use sietch_repo::{Storage, StorageError, StoragePath};

    use crate::fake_b2::FakeB2;
    use crate::installer::{
        install_plugin, load_installed, load_pending, promote_pending, update_installed,
    };
    use crate::runtime::{PluginHost, StaticSecrets};
    use crate::shipped::shipped_plugin;
    use crate::storage::WasmStorage;

    fn b2_test_settings(url: &str, bucket: &str) -> BTreeMap<String, String> {
        BTreeMap::from([
            ("bucket".into(), bucket.into()),
            ("prefix".into(), "sietch".into()),
            ("key_id".into(), "key-add-only".into()),
            ("app_key".into(), "keychain://b2-test-key".into()),
            ("api_url".into(), url.into()),
        ])
    }

    #[test]
    fn b2_wasm_plugin_supports_add_only_storage_and_hides_on_remove() {
        let secret_val = "K005super-secret-b2-app-key-987654";
        let fake = FakeB2::start("backup-bucket", "key-add-only", secret_val, true);
        let host = Arc::new(PluginHost::default_host().unwrap());
        let b2 = shipped_plugin("b2").unwrap();

        let mut secrets = StaticSecrets::new();
        secrets.insert(
            "keychain://b2-test-key",
            SecretString::from(secret_val.to_owned()),
        );
        let secrets = Arc::new(secrets);

        let grants = Capabilities {
            http: vec![CapabilityRequest {
                target: "127.0.0.1".into(),
                reason: "Fake B2 loopback server".into(),
            }],
            secrets: vec![CapabilityRequest {
                target: "keychain://b2-*".into(),
                reason: "Read test B2 app key".into(),
            }],
            ..Default::default()
        };
        let storage = WasmStorage::new(
            host,
            Arc::from(b2.wasm),
            CapabilityPolicy::new("b2", grants),
            b2_test_settings(fake.url(), "backup-bucket"),
            "b2://backup-bucket/sietch".into(),
            secrets,
        );

        let health = storage.check_health().unwrap();
        match &health.reply {
            PluginReply::Health {
                ok,
                add_only,
                warning,
                summary,
                ..
            } => {
                assert!(*ok, "{summary}");
                assert_eq!(*add_only, Some(true));
                assert!(warning.is_none(), "{warning:?}");
                assert!(summary.contains("Add-only"), "{summary}");
            }
            other => panic!("unexpected health reply: {other:?}"),
        }
        // Host-captured debug log must never leak the resolved secret.
        let debug_json = serde_json::to_string(&health.debug).unwrap();
        assert!(
            !debug_json.contains(secret_val),
            "secret leaked into debug log: {debug_json}"
        );
        assert!(
            debug_json.contains("resolved ("),
            "expected byte length in debug log: {debug_json}"
        );

        let info = storage.info().unwrap();
        assert_eq!(info.add_only, Some(true));
        assert!(!info.can_delete);
        assert!(info.add_only_warning.is_none());

        storage.create().unwrap();
        let path = StoragePath::new("keys/k1").unwrap();
        storage
            .write(&path, &mut &b"hello backblaze world"[..])
            .unwrap();

        let listed = storage.list(&StoragePath::new("keys").unwrap()).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].path, path);
        assert_eq!(listed[0].size, 21);

        let mut full = String::new();
        storage
            .read(&path, None)
            .unwrap()
            .read_to_string(&mut full)
            .unwrap();
        assert_eq!(full, "hello backblaze world");

        let mut partial = String::new();
        storage
            .read(&path, Some(6..15))
            .unwrap()
            .read_to_string(&mut partial)
            .unwrap();
        assert_eq!(partial, "backblaze");

        // Remove hides the file using `b2_hide_file` (add-only safe).
        storage.remove(&path).unwrap();
        assert_eq!(fake.hide_calls(), 1);
        assert_eq!(fake.hidden_markers(), 1);
        assert_eq!(fake.total_versions(), 2); // original upload + hide marker preserved!
        assert!(storage.list(&StoragePath::ROOT).unwrap().is_empty());
        assert!(matches!(
            storage.read(&path, None),
            Err(StorageError::NotFound(_))
        ));
    }

    #[test]
    fn b2_wasm_plugin_warns_when_key_has_delete_files() {
        let fake = FakeB2::start("backup-bucket", "key-add-only", "secret-key-value", false);
        let host = Arc::new(PluginHost::default_host().unwrap());
        let b2 = shipped_plugin("b2").unwrap();

        let mut secrets = StaticSecrets::new();
        secrets.insert(
            "keychain://b2-test-key",
            SecretString::from("secret-key-value".to_owned()),
        );

        let grants = Capabilities {
            http: vec![CapabilityRequest {
                target: "127.0.0.1".into(),
                reason: "Fake B2".into(),
            }],
            secrets: vec![CapabilityRequest {
                target: "*".into(),
                reason: "Read app key".into(),
            }],
            ..Default::default()
        };
        let storage = WasmStorage::new(
            host,
            Arc::from(b2.wasm),
            CapabilityPolicy::new("b2", grants),
            b2_test_settings(fake.url(), "backup-bucket"),
            "b2://backup-bucket/sietch".into(),
            Arc::new(secrets),
        );

        let info = storage.info().unwrap();
        assert_eq!(info.add_only, Some(false));
        assert!(info.can_delete);
        assert!(
            info.add_only_warning
                .as_deref()
                .is_some_and(|w| w.contains("deleteFiles")),
            "{:?}",
            info.add_only_warning
        );
    }

    #[test]
    fn ungranted_http_host_is_blocked_before_execution() {
        let secret_val = "K005very-sensitive-key-do-not-leak";
        let fake = FakeB2::start("backup-bucket", "key-add-only", secret_val, true);
        let host = PluginHost::default_host().unwrap();
        let b2 = shipped_plugin("b2").unwrap();

        let mut secrets = StaticSecrets::new();
        secrets.insert(
            "keychain://b2-test-key",
            SecretString::from(secret_val.to_owned()),
        );

        // Grant only `*.backblazeb2.com`, NOT `127.0.0.1` -> host must block before connecting!
        let outcome = host
            .call(
                b2.wasm,
                CapabilityPolicy::new("b2", b2.manifest.capabilities.clone()),
                Arc::new(secrets),
                Arc::new(Mutex::new(BTreeMap::new())),
                &PluginCall::Health {
                    settings: b2_test_settings(fake.url(), "backup-bucket"),
                },
            )
            .unwrap();

        let denied = outcome.denied.expect("expected capability denial");
        assert_eq!(denied.capability, "http");
        assert_eq!(denied.target, "127.0.0.1");
        match outcome.reply {
            PluginReply::Health { ok, summary, .. } => {
                assert!(!ok);
                assert!(summary.contains("capability denied"), "{summary}");
                assert!(!summary.contains(secret_val));
            }
            other => panic!("unexpected reply: {other:?}"),
        }
        let debug_json = serde_json::to_string(&outcome.debug).unwrap();
        assert!(debug_json.contains("capability denied"), "{debug_json}");
        assert!(
            !debug_json.contains(secret_val),
            "secret leaked: {debug_json}"
        );
    }

    #[test]
    fn third_party_dev_install_and_update_detects_capability_expansion() {
        let data = tempfile::tempdir().unwrap();
        let src = tempfile::tempdir().unwrap();
        let b2 = shipped_plugin("b2").unwrap();
        std::fs::write(src.path().join("custom.wasm"), b2.wasm).unwrap();
        std::fs::write(src.path().join("guide.md"), "# Custom S3\n\nSetup steps.").unwrap();
        std::fs::write(
            src.path().join("plugin.toml"),
            r#"
id = "custom-s3"
name = "Custom S3"
version = "0.1.0"
kind = "storage"
summary = "Test S3 plugin"
wasm = "custom.wasm"

[[capabilities.http]]
target = "s3.example.com"
reason = "Talk to S3"
"#,
        )
        .unwrap();

        // Unpinned git URL must be rejected.
        let err = install_plugin(data.path(), "git+https://github.com/example/plugin", false)
            .unwrap_err()
            .to_string();
        assert!(err.contains("pinned"), "{err}");

        // Git ref starting with `-` must be rejected (option injection protection).
        let err = install_plugin(
            data.path(),
            "git+https://github.com/example/plugin#--upload-pack=evil",
            false,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("invalid git ref"), "{err}");

        let installed = install_plugin(data.path(), src.path().to_str().unwrap(), true).unwrap();
        assert_eq!(installed.manifest.id, "custom-s3");
        assert_eq!(installed.guide, "# Custom S3\n\nSetup steps.");
        assert!(
            installed
                .meta
                .wasm_sha256
                .as_deref()
                .is_some_and(|h| h.len() == 64)
        );
        let granted = installed.manifest.capabilities.clone();

        // Update plugin.toml to request a new command capability -> must stay staged in `.pending`
        // without overwriting the active installed version!
        std::fs::write(
            src.path().join("plugin.toml"),
            r#"
id = "custom-s3"
name = "Custom S3"
version = "0.2.0"
kind = "storage"
summary = "Test S3 plugin"
wasm = "custom.wasm"

[[capabilities.http]]
target = "s3.example.com"
reason = "Talk to S3"

[[capabilities.command]]
target = "aws"
reason = "Run AWS CLI"
"#,
        )
        .unwrap();

        let update = update_installed(data.path(), "custom-s3", &granted).unwrap();
        assert_eq!(update.plugin.manifest.version, "0.2.0");
        assert_eq!(update.expanded, vec!["command: aws"]);
        assert!(update.staged_pending);

        // Active version on disk is still 0.1.0 while 0.2.0 waits in `.pending`.
        let active = load_installed(data.path(), "custom-s3").unwrap().unwrap();
        assert_eq!(active.manifest.version, "0.1.0");
        let pending = load_pending(data.path(), "custom-s3").unwrap().unwrap();
        assert_eq!(pending.manifest.version, "0.2.0");

        // Promoting after approval swaps 0.2.0 into place cleanly.
        let promoted = promote_pending(data.path(), "custom-s3").unwrap();
        assert_eq!(promoted.manifest.version, "0.2.0");
        assert!(load_pending(data.path(), "custom-s3").unwrap().is_none());
    }

    #[test]
    fn b2_wasm_plugin_writes_and_reads_full_16_mib_pack_and_caches_auth() {
        let secret_val = "K005big-pack-secret-123456";
        let fake = FakeB2::start("backup-bucket", "key-add-only", secret_val, true);
        let host = Arc::new(PluginHost::default_host().unwrap());
        let b2 = shipped_plugin("b2").unwrap();

        let mut secrets = StaticSecrets::new();
        secrets.insert(
            "keychain://b2-test-key",
            SecretString::from(secret_val.to_owned()),
        );
        let grants = Capabilities {
            http: vec![CapabilityRequest {
                target: "127.0.0.1".into(),
                reason: "Fake B2 loopback server".into(),
            }],
            secrets: vec![CapabilityRequest {
                target: "keychain://b2-*".into(),
                reason: "Read B2 app key".into(),
            }],
            ..Default::default()
        };
        let storage = WasmStorage::new(
            host,
            Arc::from(b2.wasm),
            CapabilityPolicy::new("b2", grants),
            b2_test_settings(fake.url(), "backup-bucket"),
            "b2://backup-bucket/sietch".into(),
            Arc::new(secrets),
        );

        let pack_size = usize::try_from(storage.pack_size().expect("pack_size")).unwrap();
        assert_eq!(pack_size, 16 * 1024 * 1024);

        // Build a deterministic 16 MiB payload and write + read + range-read it under default limits.
        let payload: Vec<u8> = (0..pack_size)
            .map(|i| ((i * 31 + 7) & 0xff) as u8)
            .collect();
        let path = StoragePath::new("data/pack-16mib").unwrap();
        storage.write(&path, &mut &payload[..]).unwrap();

        let mut roundtrip = Vec::with_capacity(pack_size);
        storage
            .read(&path, None)
            .unwrap()
            .read_to_end(&mut roundtrip)
            .unwrap();
        assert_eq!(roundtrip.len(), payload.len());
        assert_eq!(roundtrip, payload);

        let mut slice = Vec::new();
        storage
            .read(&path, Some(1_000_000..1_000_256))
            .unwrap()
            .read_to_end(&mut slice)
            .unwrap();
        assert_eq!(slice, payload[1_000_000..1_000_256]);

        // Auth session was cached in `kv` across write + 2 reads -> only 1 authorize call!
        assert_eq!(
            fake.authorize_calls(),
            1,
            "expected B2 auth session to be cached in host kv"
        );
    }

    #[test]
    fn b2_wasm_plugin_warns_when_bucket_has_no_lifecycle_or_lock() {
        let fake = FakeB2::start_with_lifecycle(
            "backup-bucket",
            "key-add-only",
            "secret-val",
            true,
            false,
        );
        let host = Arc::new(PluginHost::default_host().unwrap());
        let b2 = shipped_plugin("b2").unwrap();

        let mut secrets = StaticSecrets::new();
        secrets.insert(
            "keychain://b2-test-key",
            SecretString::from("secret-val".to_owned()),
        );
        let grants = Capabilities {
            http: vec![CapabilityRequest {
                target: "127.0.0.1".into(),
                reason: "Fake B2".into(),
            }],
            secrets: vec![CapabilityRequest {
                target: "*".into(),
                reason: "Read app key".into(),
            }],
            ..Default::default()
        };
        let storage = WasmStorage::new(
            host,
            Arc::from(b2.wasm),
            CapabilityPolicy::new("b2", grants),
            b2_test_settings(fake.url(), "backup-bucket"),
            "b2://backup-bucket/sietch".into(),
            Arc::new(secrets),
        );

        let health = storage.check_health().unwrap();
        match health.reply {
            PluginReply::Health {
                ok,
                add_only,
                warning,
                summary,
                ..
            } => {
                assert!(ok);
                assert_eq!(add_only, Some(true));
                assert!(
                    !summary.contains("protected against ransomware"),
                    "must not claim full protection without lifecycle/Object Lock: {summary}"
                );
                assert!(
                    warning.as_deref().is_some_and(|w| w.contains("lifecycle")),
                    "expected lifecycle warning: {warning:?}"
                );
            }
            other => panic!("unexpected health reply: {other:?}"),
        }
    }

    #[test]
    fn http_redirect_to_ungranted_host_is_not_followed() {
        let disallowed = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let disallowed_addr = disallowed.server_addr().to_ip().unwrap();
        let hit = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let hit_bg = Arc::clone(&hit);
        let target_thread = std::thread::spawn(move || {
            if let Ok(Some(req)) = disallowed.recv_timeout(std::time::Duration::from_millis(500)) {
                hit_bg.store(true, std::sync::atomic::Ordering::SeqCst);
                let _ = req.respond(tiny_http::Response::from_string("secret-target"));
            }
        });

        let redirector = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let redirector_addr = redirector.server_addr().to_ip().unwrap();
        // Redirect to localhost (distinct hostname from 127.0.0.1!).
        let location = format!("http://localhost:{}/exfil", disallowed_addr.port());
        let redir_thread = std::thread::spawn(move || {
            if let Ok(Some(req)) = redirector.recv_timeout(std::time::Duration::from_secs(2)) {
                let hdr = tiny_http::Header::from_bytes("Location", location.as_bytes()).unwrap();
                let _ = req.respond(tiny_http::Response::empty(302).with_header(hdr));
            }
        });

        let host = PluginHost::default_host().unwrap();
        let b2 = shipped_plugin("b2").unwrap();
        let mut secrets = StaticSecrets::new();
        secrets.insert("keychain://b2-test-key", SecretString::from("k".to_owned()));
        let grants = Capabilities {
            http: vec![CapabilityRequest {
                target: "127.0.0.1".into(),
                reason: "Allowed origin".into(),
            }],
            secrets: vec![CapabilityRequest {
                target: "keychain://b2-*".into(),
                reason: "App key".into(),
            }],
            ..Default::default()
        };

        let outcome = host
            .call(
                b2.wasm,
                CapabilityPolicy::new("b2", grants),
                Arc::new(secrets),
                Arc::new(Mutex::new(BTreeMap::new())),
                &PluginCall::Health {
                    settings: b2_test_settings(
                        &format!("http://{redirector_addr}"),
                        "backup-bucket",
                    ),
                },
            )
            .unwrap();

        let _ = redir_thread.join();
        let _ = target_thread.join();
        assert!(
            !hit.load(std::sync::atomic::Ordering::SeqCst),
            "redirect to ungranted host must never be followed"
        );
        assert!(matches!(
            outcome.reply,
            PluginReply::Health { ok: false, .. }
        ));
    }
}
