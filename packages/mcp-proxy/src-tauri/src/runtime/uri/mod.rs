use crate::{service::Options, RuntimeError};
use std::path::Path;
#[cfg(any(target_os = "linux", test))]
mod linux;
#[cfg(any(target_os = "macos", test))]
mod macos;
#[cfg(windows)]
mod windows;
pub fn install(options: &Options, executable: &Path, remove: bool) -> Result<(), RuntimeError> {
    #[cfg(windows)]
    {
        windows::install(options, executable, remove)
    }
    #[cfg(target_os = "linux")]
    {
        linux::install(options, executable, remove)
    }
    #[cfg(target_os = "macos")]
    {
        macos::install(options, executable, remove)
    }
}

#[cfg(any(unix, test))]
fn digest(bytes: impl AsRef<[u8]>) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes.as_ref()))
}
#[cfg(any(unix, test))]
fn public_file(path: &Path) -> Result<Option<Vec<u8>>, RuntimeError> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(RuntimeError::StorageUnavailable),
        Ok(meta) if meta.is_file() && !linked(&meta) => crate::files::read(path, 64 * 1024 * 1024)
            .map(Some)
            .map_err(|_| RuntimeError::StorageUnavailable),
        Ok(_) => Err(RuntimeError::StorageConflict),
    }
}
#[cfg(any(unix, test))]
fn linked(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(unix)]
    {
        meta.file_type().is_symlink()
    }
}
#[cfg(any(target_os = "macos", test))]
fn quote_shell(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}
#[cfg(unix)]
fn execute(program: &str, args: &[&str]) -> Result<String, RuntimeError> {
    use std::{
        io::Read,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command.spawn().map_err(|_| RuntimeError::Unavailable)?;
    let stdout = child.stdout.take().ok_or(RuntimeError::Unavailable)?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.take(65537).read_to_end(&mut bytes).map(|_| bytes)
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    let success = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let bytes = reader
        .join()
        .map_err(|_| RuntimeError::Unavailable)?
        .map_err(|_| RuntimeError::Unavailable)?;
    if !success || bytes.len() > 65536 {
        return Err(RuntimeError::Unavailable);
    }
    String::from_utf8(bytes).map_err(|_| RuntimeError::InvalidFrame)
}
