//! Protected local persistence, shared lock naming with the existing provider.
use crate::RuntimeError;
use rand_core::{OsRng, RngCore};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

#[cfg(unix)]
#[path = "unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;

const MAX_FILE_BYTES: u64 = 1_048_576;
type FileIdentity = (u64, u64);
struct CurrentFile {
    bytes: Option<Zeroizing<Vec<u8>>>,
    identity: Option<FileIdentity>,
}

fn unavailable(_: io::Error) -> RuntimeError {
    RuntimeError::StorageUnavailable
}
#[cfg(windows)]
pub(crate) fn with_private_security<T>(
    operation: impl FnOnce(*mut core::ffi::c_void) -> io::Result<T>,
) -> Result<T, RuntimeError> {
    platform::with_security(operation).map_err(unavailable)
}
#[cfg(windows)]
pub(crate) fn same_process_user(
    process: windows_sys::Win32::Foundation::HANDLE,
) -> Result<bool, RuntimeError> {
    Ok(platform::process_sid(process).map_err(unavailable)?
        == platform::current_process_sid().map_err(unavailable)?)
}
fn sibling(filename: &Path, suffix: &str) -> Result<PathBuf, RuntimeError> {
    let mut name = filename
        .file_name()
        .ok_or(RuntimeError::StorageUnavailable)?
        .to_os_string();
    name.push(suffix);
    Ok(filename.with_file_name(name))
}
fn validate_path(path: &Path) -> Result<(), RuntimeError> {
    if !path.is_absolute()
        || path.file_name().is_none()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(RuntimeError::StorageUnavailable);
    }
    Ok(())
}
fn check_hierarchy(path: &Path) -> Result<(), RuntimeError> {
    for parent in path.ancestors() {
        match fs::symlink_metadata(parent) {
            Ok(metadata) if platform::linked(&metadata) => {
                return Err(RuntimeError::StorageConflict)
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(unavailable(error)),
        }
    }
    Ok(())
}
fn ensure_directory(path: &Path) -> Result<(), RuntimeError> {
    check_hierarchy(path)?;
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => return Ok(()),
        Ok(_) => return Err(RuntimeError::StorageUnavailable),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(unavailable(error)),
    }
    if let Some(parent) = path.parent() {
        ensure_directory(parent)?;
    }
    match platform::create_directory(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(unavailable(error)),
    }
    check_hierarchy(path)?;
    if !fs::metadata(path).map_err(unavailable)?.is_dir() {
        return Err(RuntimeError::StorageConflict);
    }
    Ok(())
}

pub fn prepare_directory(path: &Path) -> Result<(), RuntimeError> {
    if !path.is_absolute() {
        return Err(RuntimeError::StorageUnavailable);
    }
    ensure_directory(path)
}

/// Called only while the corresponding settings writer lock is held. Never overwrite a backup.
pub(crate) fn preserve_backup(path: &Path, bytes: &[u8]) -> Result<(), RuntimeError> {
    match platform::create_file(path) {
        Ok(mut file) => file.write_all(bytes).map_err(unavailable),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            if read_current(path)?.bytes.as_ref().map(|v| v.as_slice()) == Some(bytes) {
                Ok(())
            } else {
                Err(RuntimeError::StorageConflict)
            }
        }
        Err(error) => Err(unavailable(error)),
    }
}

fn path_identity(path: &Path) -> Result<Option<(u64, u64)>, RuntimeError> {
    check_hierarchy(path)?;
    match platform::open_file(path) {
        Ok(file) => {
            if !file.metadata().map_err(unavailable)?.is_file() {
                return Err(RuntimeError::StorageConflict);
            }
            platform::identity(&file).map(Some).map_err(unavailable)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(unavailable(error)),
    }
}

struct OwnedFile {
    path: PathBuf,
    file: Option<File>,
    identity: (u64, u64),
}
impl OwnedFile {
    fn create(path: PathBuf) -> io::Result<Self> {
        let file = platform::create_file(&path)?;
        let identity = platform::identity(&file)?;
        Ok(Self {
            path,
            file: Some(file),
            identity,
        })
    }
    fn remove(&mut self) -> Result<(), RuntimeError> {
        if self.file.is_none() {
            return Ok(());
        }
        self.verify()?;
        // Windows marks this exact handle for deletion before closing, so replacement
        // filenames cannot redirect cleanup to another owner's file.
        platform::remove_owned(self.file.as_ref().unwrap(), &self.path).map_err(unavailable)?;
        self.file.take();
        Ok(())
    }
    fn verify(&self) -> Result<(), RuntimeError> {
        if path_identity(&self.path)? != Some(self.identity) {
            return Err(RuntimeError::StorageConflict);
        }
        Ok(())
    }
}
impl Drop for OwnedFile {
    fn drop(&mut self) {
        let _ = self.remove();
    }
}

fn lock(filename: &Path, wait: Duration) -> Result<OwnedFile, RuntimeError> {
    let path = sibling(filename, ".lock")?;
    let start = Instant::now();
    let mut delay = Duration::from_millis(20);
    #[cfg(windows)]
    let mut retried_unconfirmed_permission = false;
    loop {
        // CREATE_NEW never follows an existing final link. Probe ancestors here;
        // a Windows delete-pending lock itself may temporarily deny metadata/open.
        check_hierarchy(path.parent().ok_or(RuntimeError::StorageUnavailable)?)?;
        match OwnedFile::create(path.clone()) {
            Ok(lease) => return Ok(lease),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            #[cfg(windows)]
            Err(error) if matches!(error.raw_os_error(), Some(5 | 32 | 33)) => {
                if fs::symlink_metadata(&path).is_err() {
                    if retried_unconfirmed_permission {
                        return Err(unavailable(error));
                    }
                    retried_unconfirmed_permission = true;
                }
            }
            Err(error) => return Err(unavailable(error)),
        }
        let remaining = wait.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            return Err(RuntimeError::StorageTimeout);
        }
        thread::sleep(delay.min(remaining));
        delay = (delay * 2).min(Duration::from_millis(200));
    }
}

fn read_current(path: &Path) -> Result<CurrentFile, RuntimeError> {
    check_hierarchy(path)?;
    let file = match platform::open_file(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(CurrentFile {
                bytes: None,
                identity: None,
            })
        }
        Err(error) => return Err(unavailable(error)),
    };
    let metadata = file.metadata().map_err(unavailable)?;
    if !metadata.is_file() || platform::linked(&metadata) {
        return Err(RuntimeError::StorageConflict);
    }
    platform::private(&file)?;
    let identity = platform::identity(&file).map_err(unavailable)?;
    if path_identity(path)? != Some(identity) {
        return Err(RuntimeError::StorageConflict);
    }
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(unavailable)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(RuntimeError::StorageUnavailable);
    }
    Ok(CurrentFile {
        bytes: Some(bytes),
        identity: Some(identity),
    })
}

fn commit(path: &Path, expected: Option<(u64, u64)>, bytes: &[u8]) -> Result<(), RuntimeError> {
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(RuntimeError::StorageUnavailable);
    }
    let temp_path = sibling(path, &format!(".{:016x}.tmp", OsRng.next_u64()))?;
    let mut temp = OwnedFile::create(temp_path).map_err(unavailable)?;
    let file = temp.file.as_mut().ok_or(RuntimeError::StorageUnavailable)?;
    file.write_all(bytes).map_err(unavailable)?;
    file.flush().map_err(unavailable)?;
    platform::private(file)?;
    if path_identity(path)? != expected {
        return Err(RuntimeError::StorageConflict);
    }
    #[cfg(windows)]
    {
        let mut delay = Duration::from_millis(20);
        for attempt in 0..=8 {
            match fs::rename(&temp.path, path) {
                Ok(()) => {
                    temp.file.take();
                    return Ok(());
                }
                Err(error) if attempt < 8 && matches!(error.raw_os_error(), Some(5 | 32 | 33)) => {
                    thread::sleep(delay);
                    delay = (delay * 2).min(Duration::from_millis(200));
                    if path_identity(path)? != expected {
                        return Err(RuntimeError::StorageConflict);
                    }
                }
                Err(error) => return Err(unavailable(error)),
            }
        }
        Err(RuntimeError::StorageUnavailable)
    }
    #[cfg(unix)]
    {
        fs::rename(&temp.path, path).map_err(unavailable)?;
        temp.file.take();
        Ok(())
    }
}

/// Hold the shared `.lock` while reading and atomically publishing an optional replacement.
/// A missing file is distinct from an unreadable/unsafe file. No stale lock is stolen.
pub(crate) struct Transaction<'a> {
    path: &'a Path,
    current: CurrentFile,
}
impl Transaction<'_> {
    pub(crate) fn read(&self) -> Option<&[u8]> {
        self.current.bytes.as_ref().map(|bytes| bytes.as_slice())
    }
    pub(crate) fn write(&mut self, bytes: &[u8]) -> Result<(), RuntimeError> {
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(RuntimeError::TooLarge);
        }
        commit(self.path, self.current.identity, bytes)?;
        self.current = read_current(self.path)?;
        Ok(())
    }
    pub(crate) fn remove(&mut self) -> Result<(), RuntimeError> {
        if let Some(expected) = self.current.identity {
            let file = platform::open_removable(self.path).map_err(unavailable)?;
            if platform::identity(&file).map_err(unavailable)? != expected
                || path_identity(self.path)? != Some(expected)
            {
                return Err(RuntimeError::StorageConflict);
            }
            platform::remove_owned(&file, self.path).map_err(unavailable)?;
            drop(file);
            self.current = CurrentFile {
                bytes: None,
                identity: None,
            };
        }
        Ok(())
    }
}
/// Publish recovery phases while retaining one writer lock across OS side effects.
pub(crate) fn transaction<T>(
    filename: &Path,
    wait: Duration,
    operation: impl FnOnce(&mut Transaction<'_>) -> Result<T, RuntimeError>,
) -> Result<T, RuntimeError> {
    validate_path(filename)?;
    ensure_directory(filename.parent().ok_or(RuntimeError::StorageUnavailable)?)?;
    let mut lease = lock(filename, wait)?;
    let result = (|| {
        operation(&mut Transaction {
            path: filename,
            current: read_current(filename)?,
        })
    })();
    let released = lease.remove();
    match result {
        Err(error) => Err(error),
        Ok(value) => released.map(|_| value),
    }
}

pub fn update_file<T>(
    filename: &Path,
    wait: Duration,
    operation: impl FnOnce(Option<&[u8]>) -> Result<(T, Option<Vec<u8>>), RuntimeError>,
) -> Result<T, RuntimeError> {
    validate_path(filename)?;
    ensure_directory(filename.parent().ok_or(RuntimeError::StorageUnavailable)?)?;
    let mut lease = lock(filename, wait)?;
    let result = (|| {
        let current = read_current(filename)?;
        let (result, next) = operation(current.bytes.as_ref().map(|v| v.as_slice()))?;
        lease.verify()?;
        if let Some(bytes) = next {
            let bytes = Zeroizing::new(bytes);
            commit(filename, current.identity, &bytes)?;
        }
        Ok(result)
    })();
    let released = lease.remove();
    match result {
        Err(error) => Err(error),
        Ok(value) => released.map(|_| value),
    }
}

#[cfg(test)]
pub(crate) mod tests;
