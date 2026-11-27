use crate::RuntimeError;
use std::{
    fs::{File, Metadata, OpenOptions},
    io,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::Path,
};

pub(super) fn create_directory(path: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new().mode(0o700).create(path)
}
pub(super) fn create_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}
pub(super) fn open_file(path: &Path) -> io::Result<File> {
    File::open(path)
}
pub(super) fn open_removable(path: &Path) -> io::Result<File> {
    File::open(path)
}
pub(super) fn remove_owned(_file: &File, path: &Path) -> io::Result<()> {
    std::fs::remove_file(path)
}
pub(super) fn linked(metadata: &Metadata) -> bool {
    metadata.file_type().is_symlink()
}
pub(super) fn identity(file: &File) -> io::Result<(u64, u64)> {
    let metadata = file.metadata()?;
    Ok((metadata.dev(), metadata.ino()))
}
pub(super) fn private(file: &File) -> Result<(), RuntimeError> {
    unsafe extern "C" {
        fn geteuid() -> u32;
    }
    let metadata = file
        .metadata()
        .map_err(|_| RuntimeError::StorageUnavailable)?;
    if metadata.uid() != unsafe { geteuid() } || metadata.mode() & 0o077 != 0 {
        return Err(RuntimeError::StoragePermission);
    }
    Ok(())
}
