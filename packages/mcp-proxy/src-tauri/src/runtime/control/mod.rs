//! Machine-private bounded control exchange and OS-verified native service identity.
use crate::RuntimeError;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use std::{path::Path, sync::Arc, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio_util::sync::CancellationToken;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;
#[cfg(unix)]
#[path = "unix.rs"]
mod platform;
pub use platform::Peer;
trait Io: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Io for T {}
type BoxIo = Box<dyn Io>;
pub fn address() -> &'static str {
    if cfg!(windows) {
        r"\\.\pipe\dsh-mcp-proxy"
    } else {
        "/tmp/dsh-mcp-proxy/service.sock"
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Identity {
    pub pid: u32,
    pub created: String,
    pub image: std::path::PathBuf,
}
pub type Handler =
    Arc<dyn Fn(String) -> BoxFuture<'static, Result<String, RuntimeError>> + Send + Sync>;
pub struct Server {
    stop: CancellationToken,
    ended: CancellationToken,
    task: Option<tokio::task::JoinHandle<Result<(), RuntimeError>>>,
    _lease: Option<Arc<platform::Lease>>,
}
impl Server {
    pub async fn bind(address: &str, handler: Handler) -> Result<Self, RuntimeError> {
        let (mut listener, lease) = platform::Listener::bind(address).await?;
        let lease = Arc::new(lease);
        let task_lease = lease.clone();
        let stop = CancellationToken::new();
        let task_stop = stop.clone();
        let ended = CancellationToken::new();
        let task_end = ended.clone();
        let task = tokio::spawn(async move {
            let _ended = task_end.drop_guard();
            let mut jobs = tokio::task::JoinSet::new();
            let result = loop {
                tokio::select! {
                    _=task_stop.cancelled()=>break Ok(()),
                    _=jobs.join_next(),if !jobs.is_empty()=>{},
                    next=listener.accept()=>match next{
                        Ok(stream)=>{if jobs.len()>=16{drop(stream);continue;}let handler=handler.clone();let stop=task_stop.clone();jobs.spawn(async move{let _=serve(stream,handler,stop).await;});},
                        Err(error)=>break Err(error),
                    }
                }
            };
            task_stop.cancel();
            while jobs.join_next().await.is_some() {}
            drop(listener);
            drop(task_lease);
            result
        });
        Ok(Self {
            stop,
            ended,
            task: Some(task),
            _lease: Some(lease),
        })
    }
    pub async fn close(&mut self) -> Result<(), RuntimeError> {
        self.stop.cancel();
        if let Some(task) = self.task.as_mut() {
            let result = tokio::time::timeout(Duration::from_secs(10), task)
                .await
                .map_err(|_| RuntimeError::Unavailable)?;
            self.task.take();
            result.map_err(|_| RuntimeError::Unavailable)??;
        }
        self._lease.take();
        Ok(())
    }
    pub fn ended(&self) -> CancellationToken {
        self.ended.clone()
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}
pub async fn read_line<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    limit: usize,
) -> Result<String, RuntimeError> {
    let mut bytes = Vec::new();
    loop {
        let next = reader
            .fill_buf()
            .await
            .map_err(|_| RuntimeError::Unavailable)?;
        if next.is_empty() {
            return Err(RuntimeError::Unavailable);
        }
        let count = next
            .iter()
            .position(|b| *b == b'\n')
            .map(|i| i + 1)
            .unwrap_or(next.len());
        if bytes.len() + count > limit {
            return Err(RuntimeError::TooLarge);
        }
        bytes.extend_from_slice(&next[..count]);
        reader.consume(count);
        if bytes.last() == Some(&b'\n') {
            return String::from_utf8(bytes).map_err(|_| RuntimeError::Unavailable);
        }
    }
}
async fn serve(
    stream: BoxIo,
    handler: Handler,
    stop: CancellationToken,
) -> Result<(), RuntimeError> {
    let mut stream = tokio::io::BufReader::new(stream);
    let line = tokio::select! {_=stop.cancelled()=>return Ok(()),result=tokio::time::timeout(Duration::from_secs(5),read_line(&mut stream,1048576))=>result.map_err(|_|RuntimeError::Unavailable)??};
    let response = tokio::select! {
        _=stop.cancelled()=>return Ok(()),
        response=tokio::time::timeout(Duration::from_secs(60),handler(line))=>response.unwrap_or(Err(RuntimeError::Unavailable)).unwrap_or_else(|_|"ERROR\n".into()),
    };
    if response.len() > 1048576 {
        return Err(RuntimeError::TooLarge);
    }
    tokio::time::timeout(
        Duration::from_secs(5),
        stream.get_mut().write_all(response.as_bytes()),
    )
    .await
    .map_err(|_| RuntimeError::Unavailable)?
    .map_err(|_| RuntimeError::Unavailable)?;
    Ok(())
}
pub async fn exchange(
    address: &str,
    frame: &str,
    limit: usize,
    timeout: Duration,
    expected_image: &Path,
    expected: Option<&Identity>,
) -> Result<(String, Identity), RuntimeError> {
    if frame.len() > 1048576 || !frame.ends_with('\n') || limit == 0 {
        return Err(RuntimeError::Unavailable);
    }
    tokio::time::timeout(timeout, async {
        let (mut stream, peer) = platform::connect(address, expected_image).await?;
        if expected.is_some_and(|expected| *expected != peer.identity) {
            return Err(RuntimeError::Unavailable);
        }
        stream
            .write_all(frame.as_bytes())
            .await
            .map_err(|_| RuntimeError::Unavailable)?;
        let mut reader = tokio::io::BufReader::new(stream);
        let response = read_line(&mut reader, limit).await?;
        Ok((response, peer.identity.clone()))
    })
    .await
    .map_err(|_| RuntimeError::Unavailable)?
}
fn same_image(actual: &Path, expected: &Path) -> Result<bool, RuntimeError> {
    let actual = dunce::canonicalize(actual).map_err(|_| RuntimeError::Unavailable)?;
    let expected = dunce::canonicalize(expected).map_err(|_| RuntimeError::Unavailable)?;
    if cfg!(windows) {
        Ok(actual
            .to_string_lossy()
            .eq_ignore_ascii_case(&expected.to_string_lossy()))
    } else {
        Ok(actual == expected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::FutureExt;
    struct TestAddress(String);
    impl TestAddress {
        fn new() -> Self {
            #[cfg(windows)]
            {
                Self(format!(
                    r"\\.\pipe\dsh-mcp-proxy-native-test-{}",
                    crate::mcp::pool::unique()
                ))
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                let directory = std::fs::canonicalize("/tmp").unwrap().join(format!(
                    "dsh-mcp-proxy-native-test-{}",
                    crate::mcp::pool::unique()
                ));
                std::fs::DirBuilder::new()
                    .mode(0o700)
                    .create(&directory)
                    .unwrap();
                Self(directory.join("c.sock").to_string_lossy().into_owned())
            }
        }
    }
    impl Drop for TestAddress {
        fn drop(&mut self) {
            #[cfg(unix)]
            {
                let path = Path::new(&self.0);
                let parent = path.parent().unwrap();
                assert!(parent
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("dsh-mcp-proxy-native-test-"));
                let _ = std::fs::remove_file(format!("{}.owner", self.0));
                std::fs::remove_dir(parent).unwrap();
            }
        }
    }
    #[tokio::test]
    async fn control_shutdown_cancels_unsettled_handlers() {
        let owned = TestAddress::new();
        let address = owned.0.clone();
        let entered = Arc::new(tokio::sync::Notify::new());
        let mark = entered.clone();
        let handler: Handler = Arc::new(move |_| {
            let mark = mark.clone();
            async move {
                mark.notify_one();
                std::future::pending().await
            }
            .boxed()
        });
        let mut server = Server::bind(&address, handler).await.unwrap();
        let target = address.clone();
        let client = tokio::spawn(async move {
            exchange(
                &target,
                "WAIT\n",
                128,
                Duration::from_secs(2),
                &std::env::current_exe().unwrap(),
                None,
            )
            .await
        });
        entered.notified().await;
        assert!(
            tokio::time::timeout(Duration::from_millis(500), server.close())
                .await
                .is_ok()
        );
        let _ = client.await;
    }
    #[tokio::test]
    async fn control_is_exclusive_and_verifies_the_actual_server_process() {
        let owned = TestAddress::new();
        let address = owned.0.clone();
        let handler: Handler = Arc::new(|line| {
            async move {
                if line == "STATUS\n" {
                    Ok(format!("PID {} ready\n", std::process::id()))
                } else {
                    Ok("ERROR\n".into())
                }
            }
            .boxed()
        });
        let mut server = Server::bind(&address, handler.clone()).await.unwrap();
        assert!(Server::bind(&address, handler).await.is_err());
        let current = std::env::current_exe().unwrap();
        let (reply, identity) = exchange(
            &address,
            "STATUS\n",
            128,
            Duration::from_secs(1),
            &current,
            None,
        )
        .await
        .unwrap();
        assert_eq!(reply, format!("PID {} ready\n", std::process::id()));
        assert_eq!(identity.pid, std::process::id());
        let mut wrong = identity.clone();
        wrong.created.push('x');
        assert!(exchange(
            &address,
            "STATUS\n",
            128,
            Duration::from_secs(1),
            &current,
            Some(&wrong)
        )
        .await
        .is_err());
        server.close().await.unwrap();
    }
}
