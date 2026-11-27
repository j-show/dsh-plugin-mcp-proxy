use super::*;
use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash, Hasher},
    path::PathBuf,
    sync::Arc,
    thread,
};

pub(crate) fn acceptance_root() -> PathBuf {
    let local = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join(".local");
    let base = local.join("acceptance");
    for dir in [&local, &base] {
        fs::create_dir_all(dir).unwrap();
        assert!(fs::symlink_metadata(dir).unwrap().is_dir());
    }
    base
}

pub(crate) struct Fixture(PathBuf);
impl Fixture {
    pub(crate) fn new() -> Self {
        // libtest names each case; concurrent cases keep independent, repeatable paths.
        let mut key = DefaultHasher::new();
        thread::current()
            .name()
            .expect("named test thread")
            .hash(&mut key);
        let root = acceptance_root().join(format!("test-storage-{:016x}", key.finish()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn file(&self) -> PathBuf {
        self.0.join("private").join("settings.json")
    }
    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(acceptance_root().as_path()));
        assert!(fs::symlink_metadata(&self.0).unwrap().is_dir());
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn durable_install_transaction_preserves_published_recovery_state_after_failure() {
    let fixture = Fixture::new();
    let file = fixture.file();
    let result: Result<(), _> = transaction(&file, Duration::from_secs(1), |file| {
        assert!(file.read().is_none());
        file.write(b"registering")?;
        assert_eq!(fs::read(file.path).unwrap(), b"registering");
        Err(RuntimeError::Unavailable)
    });
    assert_eq!(result, Err(RuntimeError::Unavailable));
    transaction(&file, Duration::from_secs(1), |file| {
        assert_eq!(file.read().unwrap(), b"registering");
        file.write(b"registered")?;
        file.remove()
    })
    .unwrap();
    assert!(!file.exists());
    assert!(!sibling(&file, ".lock").unwrap().exists());
}

#[test]
fn atomically_commits_and_preserves_the_original_on_rejected_updates() {
    let fixture = Fixture::new();
    let file = fixture.file();
    update_file(&file, Duration::from_secs(1), |current| {
        assert!(current.is_none());
        Ok(((), Some(b"fixture-original".to_vec())))
    })
    .unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"fixture-original");
    let failed: Result<(), _> = update_file(&file, Duration::from_secs(1), |_| {
        Err(RuntimeError::InvalidSettings)
    });
    assert_eq!(failed, Err(RuntimeError::InvalidSettings));
    assert_eq!(fs::read(&file).unwrap(), b"fixture-original");
    update_file(&file, Duration::from_secs(1), |_| {
        Ok(((), Some(b"fixture-next".to_vec())))
    })
    .unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"fixture-next");
    assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
}

#[test]
fn serializes_concurrent_read_modify_write_without_lost_updates() {
    let fixture = Arc::new(Fixture::new());
    let threads: Vec<_> = (0..4)
        .map(|_| {
            let fixture = fixture.clone();
            thread::spawn(move || {
                for _ in 0..8 {
                    update_file(&fixture.file(), Duration::from_secs(5), |current| {
                        let count = current
                            .map(|s| std::str::from_utf8(s).unwrap().parse::<u32>().unwrap())
                            .unwrap_or(0);
                        Ok(((), Some((count + 1).to_string().into_bytes())))
                    })
                    .unwrap();
                }
            })
        })
        .collect();
    for child in threads {
        child.join().unwrap();
    }
    assert_eq!(fs::read(fixture.file()).unwrap(), b"32");
}

#[test]
fn honors_an_existing_writer_lock_without_stealing_it() {
    let fixture = Fixture::new();
    let file = fixture.file();
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let lock = file.with_file_name("settings.json.lock");
    fs::write(&lock, b"unknown-owner").unwrap();
    let result = update_file(&file, Duration::from_millis(40), |_| Ok(((), None)));
    assert_eq!(result, Err(RuntimeError::StorageTimeout));
    assert_eq!(fs::read(&lock).unwrap(), b"unknown-owner");
    assert!(!file.exists());
}

#[test]
fn rejects_relative_storage_paths_before_any_side_effect() {
    assert_eq!(
        update_file(Path::new("relative/fixture"), Duration::ZERO, |_| Ok((
            (),
            None
        ))),
        Err(RuntimeError::StorageUnavailable)
    );
}
#[cfg(windows)]
#[test]
fn reads_existing_windows_private_profiles_with_privileged_administrator_aces() {
    use std::io::Write;
    let fixture = Fixture::new();
    let file = fixture.file();
    prepare_directory(file.parent().unwrap()).unwrap();
    platform::create_legacy_admin_fixture(&file)
        .unwrap()
        .write_all(b"legacy-private-fixture")
        .unwrap();
    update_file(&file, Duration::from_secs(1), |bytes| {
        assert_eq!(bytes, Some(b"legacy-private-fixture".as_slice()));
        Ok(((), None))
    })
    .unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"legacy-private-fixture");
}

#[cfg(windows)]
#[test]
fn rejects_files_readable_by_everyone_before_invoking_the_store_operation() {
    use std::io::Write;
    let fixture = Fixture::new();
    let file = fixture.file();
    prepare_directory(file.parent().unwrap()).unwrap();
    platform::create_public_fixture(&file)
        .unwrap()
        .write_all(b"public-fixture")
        .unwrap();
    assert_eq!(
        update_file(&file, Duration::from_secs(1), |_| panic!(
            "unsafe input reached operation"
        )),
        Err::<(), _>(RuntimeError::StoragePermission)
    );
    assert_eq!(fs::read(&file).unwrap(), b"public-fixture");
}

#[cfg(windows)]
#[test]
fn retries_a_delete_pending_lock_until_its_last_reader_closes() {
    let fixture = Fixture::new();
    let file = fixture.file();
    let lock = file.with_file_name("settings.json.lock");
    let retained = update_file(&file, Duration::from_secs(1), |_| {
        Ok((platform::open_file(&lock).unwrap(), None))
    })
    .unwrap();
    let reader = thread::spawn(move || {
        thread::sleep(Duration::from_millis(80));
        drop(retained);
    });
    let result = update_file(&file, Duration::from_secs(1), |_| {
        Ok(((), Some(b"after-lock".to_vec())))
    });
    reader.join().unwrap();
    assert_eq!(result, Ok(()));
    assert_eq!(fs::read(&file).unwrap(), b"after-lock");
}

#[test]
fn refuses_a_replaced_lock_and_preserves_its_new_owner() {
    let fixture = Fixture::new();
    let file = fixture.file();
    let lock = file.with_file_name("settings.json.lock");
    let result = update_file(&file, Duration::from_secs(1), |_| {
        fs::remove_file(&lock).unwrap();
        fs::write(&lock, b"replacement-owner").unwrap();
        Ok(((), Some(b"must-not-commit".to_vec())))
    });
    assert_eq!(result, Err(RuntimeError::StorageConflict));
    assert_eq!(fs::read(&lock).unwrap(), b"replacement-owner");
    assert!(!file.exists());
}

#[test]
fn shares_writer_exclusion_with_a_separate_native_process() {
    let fixture = Fixture::new();
    update_file(&fixture.file(), Duration::from_secs(1), |_| {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "storage::tests::child_process_observes_the_parent_lock",
            ])
            .env("MCP_PROXY_STORAGE_LOCK_TEST", fixture.file())
            .status()
            .unwrap();
        assert!(status.success());
        Ok(((), Some(b"parent-committed".to_vec())))
    })
    .unwrap();
    assert_eq!(fs::read(fixture.file()).unwrap(), b"parent-committed");
}

#[test]
fn child_process_observes_the_parent_lock() {
    let Some(file) = std::env::var_os("MCP_PROXY_STORAGE_LOCK_TEST") else {
        return;
    };
    let file = PathBuf::from(file);
    let base = acceptance_root();
    let relative = file.strip_prefix(&base).unwrap();
    let parts: Vec<_> = relative.iter().collect();
    assert!(
        file == base.join("rust-storage/data/settings.json")
            || (parts.len() == 3
                && parts[0].to_string_lossy().starts_with("test-storage-")
                && parts[1] == "private"
                && parts[2] == "settings.json")
    );
    assert_eq!(
        update_file(&file, Duration::from_millis(40), |_| Ok(((), None))),
        Err(RuntimeError::StorageTimeout)
    );
}

#[cfg(unix)]
#[test]
fn rejects_shared_permissions_and_symbolic_links() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let fixture = Fixture::new();
    let file = fixture.file();
    update_file(&file, Duration::from_secs(1), |_| {
        Ok(((), Some(b"fixture".to_vec())))
    })
    .unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        update_file(&file, Duration::from_secs(1), |_| Ok(((), None))),
        Err(RuntimeError::StoragePermission)
    );
    let linked = file.with_file_name("link.json");
    symlink(&file, &linked).unwrap();
    assert_eq!(
        update_file(&linked, Duration::from_secs(1), |_| Ok(((), None))),
        Err(RuntimeError::StorageConflict)
    );
}
