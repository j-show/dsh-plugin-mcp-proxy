use super::*;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};
use windows_sys::Win32::{
    Foundation::{FILETIME, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{
        Pipes::GetNamedPipeServerProcessId,
        Threading::{
            CreateMutexW, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, ReleaseMutex,
            WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        },
    },
};

#[cfg(test)]
mod peer_tests {
    use super::*;
    #[test]
    fn exited_process_is_absent_even_while_the_original_handle_is_retained() {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "process::tests::owned_child_fixture"])
            .env("MCP_PROXY_OWNER_FIXTURE", "descendant")
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let original = Peer::from_pid(child.id()).unwrap();
        // Rust Child retains the original Windows handle; this never signals by PID.
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(original.exited().unwrap());
        assert!(Peer::lookup(original.identity.pid).unwrap().is_none());
    }
}

#[derive(Clone)]
pub struct Peer {
    pub identity: Identity,
    handle: Arc<OwnedHandle>,
}
impl Peer {
    pub fn from_pipe(pipe: &impl AsRawHandle, expected_image: &Path) -> Result<Self, RuntimeError> {
        let mut pid = 0;
        if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) } == 0 || pid == 0 {
            return Err(RuntimeError::Unavailable);
        }
        let peer = Self::from_pid(pid)?;
        if !same_image(&peer.identity.image, expected_image)? {
            return Err(RuntimeError::Unavailable);
        }
        Ok(peer)
    }
    pub fn from_pid(pid: u32) -> Result<Self, RuntimeError> {
        Self::lookup(pid)?.ok_or(RuntimeError::Unavailable)
    }
    pub fn lookup(pid: u32) -> Result<Option<Self>, RuntimeError> {
        let handle = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                pid,
            )
        };
        if handle.is_null() {
            if pid != 0 && std::io::Error::last_os_error().raw_os_error() == Some(87) {
                return Ok(None);
            }
            return Err(RuntimeError::Unavailable);
        }
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        if unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) } == WAIT_OBJECT_0 {
            return Ok(None);
        }
        let identity = (|| {
            if !crate::storage::same_process_user(handle.as_raw_handle())? {
                return Err(RuntimeError::Unavailable);
            }
            let mut times = [FILETIME::default(); 4];
            if unsafe {
                GetProcessTimes(
                    handle.as_raw_handle(),
                    &mut times[0],
                    &mut times[1],
                    &mut times[2],
                    &mut times[3],
                )
            } == 0
            {
                return Err(RuntimeError::Unavailable);
            }
            let created = format!(
                "{:016x}",
                (times[0].dwHighDateTime as u64) << 32 | times[0].dwLowDateTime as u64
            );
            let mut name = vec![0u16; 32768];
            let mut size = name.len() as u32;
            if unsafe {
                QueryFullProcessImageNameW(handle.as_raw_handle(), 0, name.as_mut_ptr(), &mut size)
            } == 0
            {
                return Err(RuntimeError::Unavailable);
            }
            let image = std::path::PathBuf::from(
                String::from_utf16(&name[..size as usize])
                    .map_err(|_| RuntimeError::Unavailable)?,
            );
            let image = dunce::canonicalize(image).map_err(|_| RuntimeError::Unavailable)?;
            Ok(Identity {
                pid,
                created,
                image,
            })
        })();
        match identity {
            Ok(identity) => Ok(Some(Self {
                identity,
                handle: Arc::new(handle),
            })),
            // Exit can race token/image inspection while another owner retains its handle.
            Err(_)
                if unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) } == WAIT_OBJECT_0 =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }
    pub fn exited(&self) -> Result<bool, RuntimeError> {
        match unsafe { WaitForSingleObject(self.handle.as_raw_handle(), 0) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(RuntimeError::Unavailable),
        }
    }
}
pub(super) struct Listener {
    server: NamedPipeServer,
    address: String,
}
pub(super) struct Lease {
    release: Option<std::sync::mpsc::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Lease {
    fn acquire(address: &str) -> Result<Self, RuntimeError> {
        use sha2::{Digest, Sha256};
        let name = format!(
            "Global\\dsh-mcp-proxy-service-{:x}",
            Sha256::digest(address.to_lowercase().as_bytes())
        );
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let result = crate::storage::with_private_security(|security| {
                let name = name.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
                let handle = unsafe { CreateMutexW(security.cast(), 0, name.as_ptr()) };
                if handle.is_null() {
                    return Err(std::io::Error::last_os_error());
                }
                let owned = unsafe { OwnedHandle::from_raw_handle(handle) };
                if !matches!(
                    unsafe { WaitForSingleObject(owned.as_raw_handle(), 0) },
                    WAIT_OBJECT_0 | WAIT_ABANDONED
                ) {
                    return Err(std::io::ErrorKind::WouldBlock.into());
                }
                Ok(owned)
            });
            match result {
                Ok(handle) => {
                    if ready_tx.send(Ok(())).is_ok() {
                        let _ = release_rx.recv();
                    }
                    unsafe {
                        ReleaseMutex(handle.as_raw_handle());
                    }
                }
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                }
            }
        });
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                release: Some(release_tx),
                thread: Some(thread),
            }),
            _ => {
                drop(release_tx);
                let _ = thread.join();
                Err(RuntimeError::Unavailable)
            }
        }
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.release.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
impl Listener {
    pub async fn bind(address: &str) -> Result<(Self, Lease), RuntimeError> {
        let lease = Lease::acquire(address)?;
        Ok((
            Self {
                server: create(address, true)?,
                address: address.into(),
            },
            lease,
        ))
    }
    pub async fn accept(&mut self) -> Result<BoxIo, RuntimeError> {
        self.server
            .connect()
            .await
            .map_err(|_| RuntimeError::Unavailable)?;
        let next = create(&self.address, false)?;
        let accepted = std::mem::replace(&mut self.server, next);
        Ok(Box::new(accepted))
    }
}
fn create(address: &str, first: bool) -> Result<NamedPipeServer, RuntimeError> {
    crate::storage::with_private_security(|security| unsafe {
        ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(address, security)
    })
}
pub(super) async fn connect(
    address: &str,
    expected_image: &Path,
) -> Result<(BoxIo, Peer), RuntimeError> {
    loop {
        match ClientOptions::new().open(address) {
            Ok(client) => {
                let peer = Peer::from_pipe(&client, expected_image)?;
                return Ok((Box::new(client), peer));
            }
            Err(error) if error.raw_os_error() == Some(231) => {
                tokio::time::sleep(Duration::from_millis(20)).await
            }
            Err(_) => return Err(RuntimeError::Unavailable),
        }
    }
}
