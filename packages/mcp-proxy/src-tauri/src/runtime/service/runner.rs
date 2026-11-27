//! Own the machine control lease for the complete native service lifetime.
use super::{Options, Runtime};
use crate::{control, RuntimeError};
use futures_util::FutureExt;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc, RwLock,
    },
    time::Duration,
};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

pub fn build_tag() -> &'static str {
    #[cfg(feature = "desktop")]
    {
        env!("MCP_PROXY_NATIVE_CODE_SHA256")
    }
    #[cfg(not(feature = "desktop"))]
    option_env!("MCP_PROXY_NATIVE_CODE_SHA256").unwrap_or("native-development")
}
pub fn settings_tag(path: &Path) -> String {
    let normalized: std::path::PathBuf = dunce::simplified(path).components().collect();
    let value = normalized.to_string_lossy();
    let value = if cfg!(windows) {
        value.to_lowercase()
    } else {
        value.into_owned()
    };
    format!("{:x}", Sha256::digest(value.as_bytes()))
}
struct Context {
    runtime: RwLock<Option<Arc<Runtime>>>,
    phase: AtomicU8,
    stop: Notify,
    settings: String,
}
impl Context {
    async fn handle(self: Arc<Self>, line: String) -> Result<String, RuntimeError> {
        let phase = self.phase.load(Ordering::SeqCst);
        let ready = phase == 1;
        if line == "STATUS\n" {
            return Ok(format!(
                "PID {} {}\n",
                std::process::id(),
                if ready { "ready" } else { "starting" }
            ));
        }
        if line == "NATIVE\n" {
            return Ok(format!(
                "NATIVE 1 {} {} {} {}\n",
                std::process::id(),
                match phase {
                    1 => "ready",
                    2 => "stopping",
                    3 => "failed",
                    _ => "starting",
                },
                self.settings,
                build_tag()
            ));
        }
        if line == "STOP\n" || line == format!("STOP {}\n", std::process::id()) {
            self.stop.notify_one();
            return Ok("OK\n".into());
        }
        let runtime = self
            .runtime
            .read()
            .unwrap()
            .clone()
            .ok_or(RuntimeError::Unavailable)?;
        let command = if let Some(raw) = line.strip_prefix("MANAGE ") {
            serde_json::from_str::<Value>(raw).map_err(|_| RuntimeError::InvalidJson)?
        } else {
            let ticket = line.trim_end_matches('\n');
            if ticket.len() != 43
                || !ticket
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            {
                return Err(RuntimeError::InvalidFrame);
            }
            serde_json::json!({"kind":"activate","uri":format!("mcp-proxy://associate/{ticket}")})
        };
        let value = runtime.manage(command).await;
        Ok(format!(
            "{}\n",
            serde_json::json!({"ok":true,"value":value})
        ))
    }
}
pub async fn run(options: Options, stop: CancellationToken) -> Result<(), RuntimeError> {
    run_at(options, control::address(), stop).await
}
pub async fn run_at(
    options: Options,
    address: &str,
    external: CancellationToken,
) -> Result<(), RuntimeError> {
    let context = Arc::new(Context {
        runtime: RwLock::new(None),
        phase: AtomicU8::new(0),
        stop: Notify::new(),
        settings: settings_tag(&options.settings),
    });
    let owner = context.clone();
    let handler: control::Handler = Arc::new(move |line| owner.clone().handle(line).boxed());
    let mut server = control::Server::bind(address, handler).await?;
    let ended = server.ended();
    let startup_stop = external.child_token();
    let startup = Runtime::open(options, startup_stop.clone());
    tokio::pin!(startup);
    let mut requested = false;
    let runtime = tokio::select! {
        result=&mut startup=>result,
        _=context.stop.notified()=>{requested=true;startup_stop.cancel();startup.await},
        _=external.cancelled()=>{requested=true;startup_stop.cancel();startup.await},
        _=ended.cancelled()=>{startup_stop.cancel();startup.await},
    };
    let runtime = match runtime {
        Ok(runtime) => runtime,
        Err(error) => {
            server.close().await?;
            return if requested { Ok(()) } else { Err(error) };
        }
    };
    *context.runtime.write().unwrap() = Some(runtime.clone());
    context.phase.store(1, Ordering::SeqCst);
    let mut signalled = requested;
    let mut listener_failed = false;
    loop {
        if !requested {
            tokio::select! {
                _=context.stop.notified()=>{},
                _=external.cancelled(),if !signalled=>{signalled=true;},
                _=ended.cancelled(),if !listener_failed=>{listener_failed=true;},
            }
        }
        requested = false;
        context.phase.store(2, Ordering::SeqCst);
        match runtime.close().await {
            Ok(()) => {
                server.close().await?;
                return Ok(());
            }
            Err(_) => {
                context.phase.store(3, Ordering::SeqCst);
                if listener_failed {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    requested = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn settings_identity_uses_windows_path_components_instead_of_separator_spelling() {
        assert_eq!(
            settings_tag(Path::new("C:/fixture/McpProxy/data/settings.json")),
            settings_tag(Path::new(r"c:\fixture\McpProxy\data\settings.json"))
        );
    }
    #[tokio::test]
    async fn native_service_control_serves_snapshots_then_joins_shutdown() {
        let fixture = crate::storage::tests::Fixture::new();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let address = if cfg!(windows) {
            format!(
                r"\\.\pipe\dsh-mcp-proxy-native-runner-{}",
                crate::mcp::pool::unique()
            )
        } else {
            format!(
                "/tmp/dsh-mcp-proxy-native-runner-{}/s.sock",
                crate::mcp::pool::unique()
            )
        };
        let options = Options {
            legacy_home: None,
            settings: fixture.path().join("settings.json"),
            data: fixture.path().join("data"),
            workspace: fixture.path().join("workspace"),
            resources: None,
            cwd: root.into(),
        };
        let settings = settings_tag(&options.settings);
        let target = address.clone();
        let task =
            tokio::spawn(async move { run_at(options, &target, CancellationToken::new()).await });
        let image = std::env::current_exe().unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let identity = loop {
            if let Ok((line, identity)) = control::exchange(
                &address,
                "NATIVE\n",
                512,
                Duration::from_millis(500),
                &image,
                None,
            )
            .await
            {
                if line.contains(" ready ") {
                    assert!(line.contains(&settings));
                    break identity;
                }
            }
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        let (reply, _) = control::exchange(
            &address,
            "MANAGE {\"kind\":\"snapshot\"}\n",
            1048576,
            Duration::from_secs(1),
            &image,
            Some(&identity),
        )
        .await
        .unwrap();
        let reply: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(reply["value"]["snapshot"]["pid"], std::process::id());
        let _ = control::exchange(
            &address,
            &format!("STOP {}\n", identity.pid),
            128,
            Duration::from_secs(1),
            &image,
            Some(&identity),
        )
        .await;
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(control::exchange(
            &address,
            "STATUS\n",
            128,
            Duration::from_millis(100),
            &image,
            None
        )
        .await
        .is_err());
    }
}
