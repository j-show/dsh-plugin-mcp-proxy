use super::*;
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::{
        fd::AsRawFd,
        unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
    },
};
use tokio::net::{UnixListener, UnixStream};
#[derive(Clone)]
pub struct Peer {
    pub identity: Identity,
}
impl Peer {
    pub fn from_pid(pid: u32) -> Result<Self, RuntimeError> {
        Self::lookup(pid)?.ok_or(RuntimeError::Unavailable)
    }
    pub fn lookup(pid: u32) -> Result<Option<Self>, RuntimeError> {
        match identity(pid) {
            Ok(identity) => Ok(Some(Self { identity })),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(RuntimeError::Unavailable),
        }
    }
    pub fn exited(&self) -> Result<bool, RuntimeError> {
        match identity(self.identity.pid) {
            Ok(current) => Ok(current.created != self.identity.created),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
            Err(_) => Err(RuntimeError::Unavailable),
        }
    }
}
fn identity(pid: u32) -> io::Result<Identity> {
    #[cfg(target_os = "linux")]
    {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat"))?;
        let fields = stat
            .rsplit_once(") ")
            .ok_or(io::ErrorKind::InvalidData)?
            .1
            .split_whitespace()
            .collect::<Vec<_>>();
        let created = fields
            .get(19)
            .ok_or(io::ErrorKind::InvalidData)?
            .to_string();
        let image = fs::canonicalize(format!("/proc/{pid}/exe"))?;
        Ok(Identity {
            pid,
            created,
            image,
        })
    }
    #[cfg(target_os = "macos")]
    {
        let info = macos_process_info(pid)?;
        let mut bytes = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        let count = unsafe {
            libc::proc_pidpath(pid as i32, bytes.as_mut_ptr().cast(), bytes.len() as u32)
        };
        if count <= 0 {
            let error = io::Error::last_os_error();
            // The image query can fail while the process still exists.
            macos_process_info(pid)?;
            return Err(io::Error::other(error));
        }
        let end = bytes.iter().position(|b| *b == 0).unwrap_or(count as usize);
        let image = fs::canonicalize(
            std::str::from_utf8(&bytes[..end]).map_err(|_| io::ErrorKind::InvalidData)?,
        )
        .map_err(io::Error::other)?;
        Ok(Identity {
            pid,
            created: format!("{}:{}", info.pbi_start_tvsec, info.pbi_start_tvusec),
            image,
        })
    }
}
#[cfg(target_os = "macos")]
fn macos_process_info(pid: u32) -> io::Result<libc::proc_bsdinfo> {
    #[link(name = "proc")]
    unsafe extern "C" {}
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of_val(&info) as i32;
    let length = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTBSDINFO,
            0,
            std::ptr::addr_of_mut!(info).cast(),
            size,
        )
    };
    if length == size {
        return Ok(info);
    }
    if length != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        return Err(io::Error::new(io::ErrorKind::NotFound, error));
    }
    Err(io::Error::other(error))
}
pub(super) struct Listener {
    listener: UnixListener,
    path: std::path::PathBuf,
    inode: (u64, u64),
}
pub(super) struct Lease {
    _owner: File,
}
impl Listener {
    pub async fn bind(address: &str) -> Result<(Self, Lease), RuntimeError> {
        // macOS /tmp is an OS alias to /private/tmp. Resolve this required IPC
        // base explicitly; arbitrary linked metadata paths remain rejected.
        let resolved = if let Some(relative) = address.strip_prefix("/tmp/") {
            std::fs::canonicalize("/tmp")
                .map_err(|_| RuntimeError::Unavailable)?
                .join(relative)
        } else {
            std::path::PathBuf::from(address)
        };
        let path = resolved.as_path();
        let parent = path.parent().ok_or(RuntimeError::Unavailable)?;
        crate::storage::prepare_directory(parent)?;
        let directory = fs::symlink_metadata(parent).map_err(|_| RuntimeError::Unavailable)?;
        if directory.file_type().is_symlink()
            || directory.uid() != unsafe { libc::geteuid() }
            || directory.mode() & 0o077 != 0
        {
            return Err(RuntimeError::StoragePermission);
        }
        let owner_path = format!("{}.owner", path.to_string_lossy());
        let owner = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&owner_path)
            .map_err(|_| RuntimeError::Unavailable)?;
        let metadata = owner.metadata().map_err(|_| RuntimeError::Unavailable)?;
        if !metadata.is_file()
            || metadata.uid() != unsafe { libc::geteuid() }
            || metadata.mode() & 0o077 != 0
        {
            return Err(RuntimeError::StoragePermission);
        }
        if unsafe { libc::flock(owner.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(RuntimeError::Unavailable);
        }
        let now = fs::symlink_metadata(&owner_path).map_err(|_| RuntimeError::Unavailable)?;
        if now.file_type().is_symlink()
            || now.ino() != metadata.ino()
            || now.dev() != metadata.dev()
        {
            return Err(RuntimeError::StorageConflict);
        }
        match fs::symlink_metadata(path) {
            Ok(metadata) => {
                if !metadata.file_type().is_socket() || metadata.uid() != unsafe { libc::geteuid() }
                {
                    return Err(RuntimeError::StorageConflict);
                }
                match tokio::time::timeout(Duration::from_secs(5), UnixStream::connect(path)).await
                {
                    Ok(Ok(_)) => return Err(RuntimeError::Unavailable),
                    Ok(Err(error))
                        if matches!(
                            error.raw_os_error(),
                            Some(libc::ECONNREFUSED | libc::ENOENT)
                        ) => {}
                    _ => return Err(RuntimeError::Unavailable),
                }
                let current = fs::symlink_metadata(path).map_err(|_| RuntimeError::Unavailable)?;
                if current.dev() != metadata.dev() || current.ino() != metadata.ino() {
                    return Err(RuntimeError::StorageConflict);
                }
                fs::remove_file(path).map_err(|_| RuntimeError::Unavailable)?;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(RuntimeError::Unavailable),
        }
        let listener = UnixListener::bind(path).map_err(|_| RuntimeError::Unavailable)?;
        let metadata = fs::symlink_metadata(path).map_err(|_| RuntimeError::Unavailable)?;
        Ok((
            Self {
                listener,
                path: path.to_path_buf(),
                inode: (metadata.dev(), metadata.ino()),
            },
            Lease { _owner: owner },
        ))
    }
    pub async fn accept(&mut self) -> Result<BoxIo, RuntimeError> {
        loop {
            let (stream, _) = self
                .listener
                .accept()
                .await
                .map_err(|_| RuntimeError::Unavailable)?;
            // A peer can disconnect before its credentials are read.
            if stream
                .peer_cred()
                .is_ok_and(|credentials| credentials.uid() == unsafe { libc::geteuid() })
            {
                return Ok(Box::new(stream));
            }
        }
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        if fs::symlink_metadata(&self.path).is_ok_and(|metadata| {
            metadata.file_type().is_socket() && (metadata.dev(), metadata.ino()) == self.inode
        }) {
            let _ = fs::remove_file(&self.path);
        }
    }
}
pub(super) async fn connect(
    address: &str,
    expected_image: &Path,
) -> Result<(BoxIo, Peer), RuntimeError> {
    let stream = UnixStream::connect(address)
        .await
        .map_err(|_| RuntimeError::Unavailable)?;
    let credentials = stream.peer_cred().map_err(|_| RuntimeError::Unavailable)?;
    if credentials.uid() != unsafe { libc::geteuid() } {
        return Err(RuntimeError::Unavailable);
    }
    let mut pid = credentials.pid().map(|pid| pid as u32);
    #[cfg(target_os = "macos")]
    if pid.is_none() {
        let mut raw = 0i32;
        let mut length = std::mem::size_of_val(&raw) as libc::socklen_t;
        if unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_LOCAL,
                libc::LOCAL_PEERPID,
                std::ptr::addr_of_mut!(raw).cast(),
                &mut length,
            )
        } == 0
            && raw > 0
        {
            pid = Some(raw as u32);
        }
    }
    let peer = Peer::from_pid(pid.ok_or(RuntimeError::Unavailable)?)?;
    if !same_image(&peer.identity.image, expected_image)? {
        return Err(RuntimeError::Unavailable);
    }
    Ok((Box::new(stream), peer))
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn recognizes_the_exit_of_a_verified_macos_process() {
        let mut child = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let peer = Peer::from_pid(pid);
        assert!(child.wait().unwrap().success());

        assert!(peer.unwrap().exited().unwrap());
        assert!(Peer::lookup(pid).unwrap().is_none());
    }
}
