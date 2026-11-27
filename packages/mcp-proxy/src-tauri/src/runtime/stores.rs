//! Native settings/identity storage for the service under migration.
use crate::{credentials, identity::InstallationIdentity, settings, storage, RuntimeError};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub struct SettingsStore {
    filename: PathBuf,
    wait: Duration,
}
pub struct SettingsDefaults {
    pub directory: PathBuf,
    pub identity_file: PathBuf,
    pub legacy_identity_ref: String,
}
impl SettingsStore {
    pub fn open(
        filename: &Path,
        defaults: &SettingsDefaults,
        wait: Duration,
    ) -> Result<Self, RuntimeError> {
        let parent = filename.parent().ok_or(RuntimeError::InvalidSettings)?;
        storage::update_file(filename, wait, |original| {
            let Some(original) = original else {
                let initial = settings::resolve_settings(
                    &serde_json::json!({
                        "version": 2, "directory": defaults.directory, "identityFile": defaults.identity_file,
                        "services": [], "servers": [],
                    }),
                    parent,
                )?;
                create_workspace(Path::new(initial["directory"].as_str().unwrap()))?;
                return Ok(((), Some(encode(&initial)?)));
            };
            let value: Value =
                serde_json::from_slice(original).map_err(|_| RuntimeError::InvalidSettings)?;
            if value["version"].as_f64() == Some(2.0) {
                settings::resolve_settings(&value, parent)?;
                return Ok(((), None));
            }
            let migrated = settings::migrate_legacy(&value, parent, &defaults.legacy_identity_ref)?;
            let mut backup = filename.as_os_str().to_os_string();
            backup.push(".v1.bak");
            storage::preserve_backup(Path::new(&backup), original)?;
            Ok(((), Some(encode(&migrated)?)))
        })?;
        Ok(Self {
            filename: filename.to_path_buf(),
            wait,
        })
    }
    pub fn filename(&self) -> &Path {
        &self.filename
    }
    pub fn read(&self) -> Result<Value, RuntimeError> {
        storage::update_file(&self.filename, self.wait, |current| {
            Ok((self.parse(current)?, None))
        })
    }
    pub fn update(
        &self,
        mutate: impl FnOnce(Value) -> Result<Value, RuntimeError>,
    ) -> Result<Value, RuntimeError> {
        storage::update_file(&self.filename, self.wait, |current| {
            let next = settings::resolve_settings(
                &mutate(self.parse(current)?)?,
                self.filename
                    .parent()
                    .ok_or(RuntimeError::InvalidSettings)?,
            )?;
            let bytes = encode(&next)?;
            Ok((next, Some(bytes)))
        })
    }
    fn parse(&self, bytes: Option<&[u8]>) -> Result<Value, RuntimeError> {
        let value = serde_json::from_slice(bytes.ok_or(RuntimeError::InvalidSettings)?)
            .map_err(|_| RuntimeError::InvalidSettings)?;
        settings::resolve_settings(
            &value,
            self.filename
                .parent()
                .ok_or(RuntimeError::InvalidSettings)?,
        )
    }
}
fn encode(value: &Value) -> Result<Vec<u8>, RuntimeError> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|_| RuntimeError::InvalidSettings)?;
    bytes.push(b'\n');
    Ok(bytes)
}
fn create_workspace(path: &Path) -> Result<(), RuntimeError> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    // Working directories are explicitly configured locations, not protected
    // metadata roots or a filesystem sandbox; OS Documents redirects are valid.
    builder
        .create(path)
        .map_err(|_| RuntimeError::StorageUnavailable)
}
pub struct CredentialStore {
    filename: PathBuf,
    wait: Duration,
}
impl CredentialStore {
    pub fn new(filename: PathBuf, wait: Duration) -> Self {
        Self { filename, wait }
    }
    pub fn get(&self, name: &str) -> Result<Option<String>, RuntimeError> {
        storage::update_file(&self.filename, self.wait, |current| {
            let original = credential_text(current)?;
            let migrated = credentials::flat_migration(original);
            Ok((
                credentials::read_reference(migrated.as_deref().unwrap_or(original), name)?,
                migrated.map(String::into_bytes),
            ))
        })
    }
    pub fn set(&self, name: &str, value: Option<&str>) -> Result<(), RuntimeError> {
        storage::update_file(&self.filename, self.wait, |current| {
            let original = credential_text(current)?;
            let migrated = credentials::flat_migration(original);
            let text =
                credentials::set_reference(migrated.as_deref().unwrap_or(original), name, value)?;
            Ok(((), Some(text.into_bytes())))
        })
    }
    /// Generate only while holding the writer lock. A corrupt or inaccessible key is never reset.
    pub fn identity(&self, name: &str) -> Result<InstallationIdentity, RuntimeError> {
        storage::update_file(&self.filename, self.wait, |current| {
            let original = credential_text(current)?;
            let migrated = credentials::flat_migration(original);
            let text = migrated.as_deref().unwrap_or(original);
            if let Some(pem) = credentials::read_reference(text, name)? {
                return Ok((
                    InstallationIdentity::restore(&pem)?,
                    migrated.map(String::into_bytes),
                ));
            }
            let identity = InstallationIdentity::generate()?;
            let text =
                credentials::set_reference(text, name, Some(&identity.export_private_key()))?;
            Ok((identity, Some(text.into_bytes())))
        })
    }
}
fn credential_text(bytes: Option<&[u8]>) -> Result<&str, RuntimeError> {
    std::str::from_utf8(bytes.unwrap_or_default()).map_err(|_| RuntimeError::InvalidCredentials)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::tests::Fixture;
    use std::fs;
    #[test]
    fn credential_store_migrates_recognized_flat_layout_under_its_writer_lock() {
        let fixture = Fixture::new();
        let path = fixture.path().join("identity.yaml");
        let original = b"# old fixture\nAPP_KEY: 'unchanged' # preserve\nOTHER: other\n";
        storage::update_file(&path, Duration::from_secs(1), |_| {
            Ok(((), Some(original.to_vec())))
        })
        .unwrap();
        let store = CredentialStore::new(path.clone(), Duration::from_secs(1));
        assert_eq!(store.get("APP_KEY").unwrap().as_deref(), Some("unchanged"));
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("version: 1\nrefs:\n  # old fixture\n"));
        assert!(text.contains("  APP_KEY: 'unchanged' # preserve\n"));
        store.set("APP_KEY", Some("updated")).unwrap();
        assert_eq!(store.get("OTHER").unwrap().as_deref(), Some("other"));
    }
    #[cfg(windows)]
    #[test]
    fn configured_working_directory_can_use_an_os_redirect_without_relaxing_metadata_links() {
        use std::os::windows::process::CommandExt;
        let fixture = Fixture::new();
        let base = dunce::simplified(fixture.path());
        let real = base.join("real-documents");
        let redirected = base.join("documents");
        fs::create_dir(&real).unwrap();
        // Development-only fixture creation: Node's junction API requires no
        // symlink privilege and keeps paths as argv, without shell interpretation.
        let mut launcher = std::process::Command::new(
            std::env::var("MCP_PROXY_TEST_NODE").unwrap_or_else(|_| "node".into()),
        );
        launcher.args(["--input-type=module","-e","import{symlink}from'node:fs/promises';await symlink(process.argv[1],process.argv[2],'junction')"]).arg(&real).arg(&redirected).creation_flags(0x08000000);
        let output = launcher.output().unwrap();
        assert!(
            output.status.success(),
            "{launcher:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let mut defaults = defaults(&fixture);
        defaults.directory = redirected.join("workspace");
        let store = SettingsStore::open(
            &fixture.path().join("settings.json"),
            &defaults,
            Duration::from_secs(1),
        )
        .unwrap();
        assert!(real.join("workspace").is_dir());
        assert_eq!(
            store.read().unwrap()["directory"],
            defaults.directory.to_string_lossy().as_ref()
        );
        assert_eq!(
            storage::update_file(
                &redirected.join("identity.yaml"),
                Duration::from_secs(1),
                |_| Ok(((), Some(b"must-not-write".to_vec())))
            ),
            Err(RuntimeError::StorageConflict)
        );
        assert!(!real.join("identity.yaml").exists());
    }

    fn defaults(fixture: &Fixture) -> SettingsDefaults {
        SettingsDefaults {
            directory: fixture.path().join("workspace"),
            identity_file: fixture.path().join("identity.yaml"),
            legacy_identity_ref: "MCP_PROXY_INSTALLATION_KEY".into(),
        }
    }
    #[test]
    fn native_stores_interop_fixture() {
        let Some(root) = std::env::var_os("MCP_PROXY_NATIVE_STORE_INTEROP") else {
            return;
        };
        let root = PathBuf::from(root);
        assert_eq!(
            root,
            crate::storage::tests::acceptance_root().join("rust-storage")
        );
        let data = root.join("data");
        let defaults = SettingsDefaults {
            directory: data.join("workspace"),
            identity_file: data.join("identity.yaml"),
            legacy_identity_ref: "MCP_PROXY_INSTALLATION_KEY".into(),
        };
        let store = SettingsStore::open(
            &data.join("settings.json"),
            &defaults,
            Duration::from_secs(2),
        )
        .unwrap();
        let credentials = CredentialStore::new(defaults.identity_file, Duration::from_secs(2));
        let identity = credentials.identity("MCP_PROXY_DEVICE_INTEROP").unwrap();
        let proof = root.join("endpoint.txt");
        match std::env::var("MCP_PROXY_NATIVE_STORE_INTEROP_STAGE").as_deref() {
            Ok("create") => {
                use std::io::Write;
                assert_eq!(store.read().unwrap()["services"], serde_json::json!([]));
                fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(proof)
                    .unwrap()
                    .write_all(identity.endpoint_id().as_bytes())
                    .unwrap();
            }
            Ok("verify") => {
                assert_eq!(identity.endpoint_id(), fs::read_to_string(proof).unwrap());
                assert_eq!(
                    store.read().unwrap()["services"][0]["service"],
                    "node-fixture"
                );
            }
            _ => panic!("Invalid isolated interop stage"),
        }
    }
    #[test]
    fn initializes_updates_and_reopens_native_settings_without_resetting_them() {
        let fixture = Fixture::new();
        let filename = fixture.path().join("settings.json");
        let store =
            SettingsStore::open(&filename, &defaults(&fixture), Duration::from_secs(1)).unwrap();
        assert_eq!(store.read().unwrap()["services"], serde_json::json!([]));
        store.update(|mut value| {
            value["services"] = serde_json::json!([{ "service": "fixture", "transport": "stdio", "command": "fixture-command" }]);
            Ok(value)
        }).unwrap();
        let original = fs::read(&filename).unwrap();
        let reopened =
            SettingsStore::open(&filename, &defaults(&fixture), Duration::from_secs(1)).unwrap();
        assert_eq!(
            reopened.read().unwrap()["services"][0]["command"],
            "fixture-command"
        );
        assert_eq!(fs::read(filename).unwrap(), original);
        assert!(store
            .update(|_| Ok(serde_json::json!({"invalid": true})))
            .is_err());
    }
    #[test]
    fn creates_one_persistent_identity_and_refuses_to_replace_a_corrupt_identity() {
        let fixture = Fixture::new();
        let filename = fixture.path().join("identity.yaml");
        let store = CredentialStore::new(filename.clone(), Duration::from_secs(1));
        let first = store.identity("MCP_PROXY_DEVICE_FIXTURE").unwrap();
        let original = fs::read(&filename).unwrap();
        let second = store.identity("MCP_PROXY_DEVICE_FIXTURE").unwrap();
        assert_eq!(first.endpoint_id(), second.endpoint_id());
        assert_eq!(fs::read(&filename).unwrap(), original);
        store
            .set("MCP_PROXY_DEVICE_FIXTURE", Some("invalid-fixture-key"))
            .unwrap();
        let corrupted = fs::read(&filename).unwrap();
        assert!(matches!(
            store.identity("MCP_PROXY_DEVICE_FIXTURE"),
            Err(RuntimeError::InvalidIdentity)
        ));
        assert_eq!(fs::read(&filename).unwrap(), corrupted);
    }

    #[test]
    fn migrates_legacy_settings_only_with_an_identical_protected_backup() {
        let fixture = Fixture::new();
        let filename = fixture.path().join("settings.json");
        let original = br#"{"directory":"workspace","identityFile":"identity.yaml","services":[],"server":{"origin":"https://fixture.example.test","credentialRef":"FIXTURE_TOKEN"}}"#;
        storage::update_file(&filename, Duration::from_secs(1), |_| {
            Ok(((), Some(original.to_vec())))
        })
        .unwrap();
        let store =
            SettingsStore::open(&filename, &defaults(&fixture), Duration::from_secs(1)).unwrap();
        assert_eq!(
            fs::read(fixture.path().join("settings.json.v1.bak")).unwrap(),
            original
        );
        let value = store.read().unwrap();
        assert_eq!(value["servers"][0]["credentialRef"], "FIXTURE_TOKEN");
        assert_eq!(
            value["servers"][0]["identityRef"],
            "MCP_PROXY_INSTALLATION_KEY"
        );
        assert_eq!(value["servers"][0]["mode"], "legacy");
        storage::update_file(&filename, Duration::from_secs(1), |_| {
            Ok(((), Some(original.to_vec())))
        })
        .unwrap();
        let backup = fixture.path().join("settings.json.v1.bak");
        storage::update_file(&backup, Duration::from_secs(1), |_| {
            Ok(((), Some(b"conflicting-backup".to_vec())))
        })
        .unwrap();
        assert!(matches!(
            SettingsStore::open(&filename, &defaults(&fixture), Duration::from_secs(1)),
            Err(RuntimeError::StorageConflict)
        ));
        assert_eq!(fs::read(filename).unwrap(), original);
        assert_eq!(fs::read(backup).unwrap(), b"conflicting-backup");
    }

    #[test]
    fn concurrent_identity_requests_restore_the_same_generated_key() {
        let fixture = Fixture::new();
        let filename = fixture.path().join("identity.yaml");
        let children: Vec<_> = (0..4)
            .map(|_| {
                let filename = filename.clone();
                std::thread::spawn(move || {
                    CredentialStore::new(filename, Duration::from_secs(5))
                        .identity("MCP_PROXY_DEVICE_FIXTURE")
                        .unwrap()
                        .endpoint_id()
                        .to_owned()
                })
            })
            .collect();
        let ids: Vec<_> = children
            .into_iter()
            .map(|child| child.join().unwrap())
            .collect();
        assert!(ids.iter().all(|id| id == &ids[0]));
    }
}
