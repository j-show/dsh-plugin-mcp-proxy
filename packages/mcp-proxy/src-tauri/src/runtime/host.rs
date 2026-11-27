//! Native desktop supervisor; IPC contract remains independent of the WebView.
use crate::{
    control::{self, Identity, Peer},
    service::{self, Options},
    RuntimeError,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex as SyncMutex,
    },
    time::Duration,
};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
type Emit = Arc<dyn Fn(&str, Value) + Send + Sync>;
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Launch {
    pub resources: PathBuf,
    pub executable: PathBuf,
    pub cwd: PathBuf,
    pub documents: PathBuf,
    pub args: Vec<String>,
    pub locale: String,
    pub register_protocol: bool,
}
pub struct Host {
    launch: Launch,
    options: Options,
    emit: Emit,
    peer: Mutex<Option<Peer>>,
    child: SyncMutex<Option<crate::service_process::Child>>,
    stop: CancellationToken,
    poll: Mutex<Option<tokio::task::JoinHandle<()>>>,
    state: SyncMutex<Value>,
    protocol: AtomicBool,
    close: Mutex<()>,
    startup: Mutex<()>,
}
pub fn options(launch: &Launch) -> Result<Options, RuntimeError> {
    if !launch.cwd.is_absolute() || !launch.documents.is_absolute() {
        return Err(RuntimeError::InvalidSettings);
    }
    let data = if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(RuntimeError::InvalidSettings)?)
            .join("McpProxy/data")
    } else if cfg!(target_os = "macos") {
        dirs::home_dir()
            .ok_or(RuntimeError::InvalidSettings)?
            .join("Library/Application Support/McpProxy/data")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or(
                dirs::home_dir()
                    .ok_or(RuntimeError::InvalidSettings)?
                    .join(".local/share"),
            )
            .join("mcp-proxy/data")
    };
    if !data.is_absolute() {
        return Err(RuntimeError::InvalidSettings);
    }
    let mut settings = None;
    let mut args = launch.args.iter();
    while let Some(arg) = args.next() {
        if arg == "--profile" {
            if args.next().is_none_or(|value| value != "mcp-proxy") {
                return Err(RuntimeError::InvalidSettings);
            }
            continue;
        }
        if arg
            .strip_prefix("--profile=")
            .is_some_and(|value| value != "mcp-proxy")
        {
            return Err(RuntimeError::InvalidSettings);
        }
        if arg == "--config" {
            settings = Some(args.next().ok_or(RuntimeError::InvalidSettings)?.clone());
        } else if let Some(value) = arg.strip_prefix("--config=") {
            settings = Some(value.into());
        }
    }
    let settings = match settings {
        Some(value) => PathBuf::from(crate::settings::resolve_path(&launch.cwd, &value)?),
        None => data.join("settings.json"),
    };
    let legacy_home = std::env::var_os("DSH_HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from);
    if legacy_home.as_ref().is_some_and(|home| !home.is_absolute()) {
        return Err(RuntimeError::InvalidSettings);
    }
    Ok(Options {
        legacy_home,
        settings,
        data,
        workspace: launch.documents.join("mcp-proxy-workspace"),
        resources: Some(launch.resources.clone()),
        cwd: launch.cwd.clone(),
    })
}
impl Host {
    pub fn new(launch: Launch, emit: Emit) -> Result<Arc<Self>, RuntimeError> {
        if dunce::canonicalize(&launch.executable).map_err(|_| RuntimeError::Unavailable)?
            != dunce::canonicalize(std::env::current_exe().map_err(|_| RuntimeError::Unavailable)?)
                .map_err(|_| RuntimeError::Unavailable)?
        {
            return Err(RuntimeError::Unavailable);
        }
        let options = options(&launch)?;
        let host = Arc::new(Self {
            protocol: AtomicBool::new(!launch.register_protocol),
            launch,
            options,
            emit,
            peer: Mutex::new(None),
            child: SyncMutex::new(None),
            stop: CancellationToken::new(),
            poll: Mutex::new(None),
            state: SyncMutex::new(Value::Null),
            close: Mutex::new(()),
            startup: Mutex::new(()),
        });
        host.publish("starting", None);
        Ok(host)
    }
    pub async fn start(self: &Arc<Self>) -> Result<Value, RuntimeError> {
        let _startup = self.startup.lock().await;
        if self.stop.is_cancelled() {
            return Err(RuntimeError::Cancelled);
        }
        let result = self.start_inner().await;
        if result.is_err() {
            self.publish("startupFailed", None);
            (self.emit)("show", Value::Null);
        }
        result
    }
    async fn start_inner(self: &Arc<Self>) -> Result<Value, RuntimeError> {
        let mut expected = None;
        match status(&self.options, &self.launch.executable, None).await {
            Ok((identity, _)) => {
                self.owner(identity.clone()).await?;
                expected = Some(identity);
            }
            Err(RuntimeError::StorageConflict) => return Err(RuntimeError::StorageConflict),
            Err(_) => {}
        }
        if expected.is_none() {
            let child = crate::service_process::spawn(
                &self.launch.executable,
                &self.options,
                &self.launch.cwd,
            )?;
            let identity = Peer::from_pid(child.id())?.identity;
            *self.child.lock().unwrap() = Some(child);
            self.owner(identity.clone()).await?;
            expected = Some(identity);
        }
        let expected = expected.unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        loop {
            if self.stop.is_cancelled() {
                return Err(RuntimeError::Cancelled);
            }
            let peer = Peer::from_pid(expected.pid)?;
            if peer.identity != expected || peer.exited()? {
                return Err(RuntimeError::Unavailable);
            }
            if let Ok((_, ready)) =
                status(&self.options, &self.launch.executable, Some(&expected)).await
            {
                if ready {
                    break;
                }
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(RuntimeError::Unavailable);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let reply = self.request(serde_json::json!({"kind":"snapshot"})).await?;
        self.publish("ready", Some(reply["snapshot"].clone()));
        if self.launch.register_protocol {
            self.register().await?;
        }
        let weak = Arc::downgrade(self);
        let stop = self.stop.clone();
        *self.poll.lock().await = Some(tokio::spawn(async move {
            loop {
                tokio::select! {_=stop.cancelled()=>break,_=tokio::time::sleep(Duration::from_secs(1))=>{}}
                let Some(host) = weak.upgrade() else {
                    break;
                };
                let exited = host
                    .child
                    .lock()
                    .unwrap()
                    .as_mut()
                    .and_then(|child| child.try_wait().ok().flatten());
                if let Some(status) = exited {
                    if status.success() {
                        (host.emit)("exit", Value::Null);
                    } else {
                        host.publish("startupFailed", None);
                        (host.emit)("show", Value::Null);
                    }
                    break;
                }
                let reply = tokio::select! {_=stop.cancelled()=>break,reply=host.request(serde_json::json!({"kind":"snapshot"}))=>reply};
                match reply {
                    Ok(reply) => host.publish(
                        if host.protocol.load(Ordering::SeqCst) {
                            "ready"
                        } else {
                            "protocolFailed"
                        },
                        Some(reply["snapshot"].clone()),
                    ),
                    Err(_) => host.publish("startupFailed", None),
                }
            }
        }));
        if let Some(uri) = self
            .launch
            .args
            .iter()
            .find(|arg| arg.starts_with("mcp-proxy:"))
        {
            self.activate(uri).await?;
        }
        Ok(self.state.lock().unwrap().clone())
    }
    async fn owner(&self, identity: Identity) -> Result<(), RuntimeError> {
        let peer = Peer::from_pid(identity.pid)?;
        if peer.identity != identity {
            return Err(RuntimeError::StorageConflict);
        }
        *self.peer.lock().await = Some(peer);
        (self.emit)(
            "owner",
            serde_json::json!({"pid":identity.pid,"created":identity.created,"image":identity.image,"settingsFile":self.options.settings}),
        );
        Ok(())
    }
    async fn request(&self, command: Value) -> Result<Value, RuntimeError> {
        let expected = self
            .peer
            .lock()
            .await
            .as_ref()
            .map(|peer| peer.identity.clone())
            .ok_or(RuntimeError::Unavailable)?;
        let (line, _) = control::exchange(
            control::address(),
            &format!("MANAGE {command}\n"),
            1048576,
            Duration::from_secs(60),
            &self.launch.executable,
            Some(&expected),
        )
        .await?;
        let envelope: Value =
            serde_json::from_str(&line).map_err(|_| RuntimeError::InvalidFrame)?;
        if envelope["ok"] != true {
            return Err(RuntimeError::Unavailable);
        }
        let reply = envelope["value"].clone();
        if reply["ok"] == true {
            let snapshot = &reply["snapshot"];
            if snapshot["version"] != 2
                || snapshot["pid"] != expected.pid
                || snapshot["settingsFile"]
                    .as_str()
                    .is_none_or(|file| !same_path(Path::new(file), &self.options.settings))
            {
                return Err(RuntimeError::StorageConflict);
            }
        }
        Ok(reply)
    }
    pub async fn manage(&self, command: Value) -> Result<Value, RuntimeError> {
        if command["kind"] == "activate" {
            return Err(RuntimeError::InvalidFrame);
        }
        self.request(command).await
    }
    pub async fn activate(&self, uri: &str) -> Result<(), RuntimeError> {
        if !self.activate_checked(uri).await? {
            (self.emit)("show", Value::Null);
        }
        Ok(())
    }
    pub(crate) async fn activate_checked(&self, uri: &str) -> Result<bool, RuntimeError> {
        crate::activation::parse_activation(uri)?;
        Ok(self
            .request(serde_json::json!({"kind":"activate","uri":uri}))
            .await?["ok"]
            == true)
    }
    pub async fn register(&self) -> Result<(), RuntimeError> {
        let options = self.options.clone();
        let exe = self.launch.executable.clone();
        let success =
            tokio::task::spawn_blocking(move || crate::uri::install(&options, &exe, false))
                .await
                .map_err(|_| RuntimeError::Unavailable)?
                .is_ok();
        self.protocol.store(success, Ordering::SeqCst);
        self.publish(if success { "ready" } else { "protocolFailed" }, None);
        Ok(())
    }
    fn publish(&self, bootstrap: &str, snapshot: Option<Value>) {
        let mut state = self.state.lock().unwrap();
        let snapshot = snapshot.or_else(|| state.get("snapshot").cloned());
        let chinese = self.launch.locale.to_ascii_lowercase().starts_with("zh");
        let text = |key: &str| match (chinese, key) {
            (true, "show") => "显示配置窗口",
            (true, "exit") => "退出",
            (true, "connecting") => "连接中",
            (true, "connected") => "已连接",
            (true, "reconnecting") => "重连中",
            (true, "disconnected") => "已断开",
            (true, _) => "连接异常",
            (false, "show") => "Show configuration",
            (false, "exit") => "Exit",
            (false, "connecting") => "Connecting",
            (false, "connected") => "Connected",
            (false, "reconnecting") => "Reconnecting",
            (false, "disconnected") => "Disconnected",
            (false, _) => "Connection error",
        };
        let servers = snapshot
            .as_ref()
            .and_then(|snapshot| snapshot["servers"].as_array())
            .map(|rows| {
                rows.iter()
                    .map(|row| {
                        format!(
                            "{} — {}",
                            row["origin"].as_str().unwrap_or(""),
                            text(row["state"].as_str().unwrap_or("error"))
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let mut next = serde_json::json!({"bootstrap":bootstrap,"menu":{"show":text("show"),"exit":text("exit"),"servers":servers}});
        if let Some(snapshot) = snapshot {
            next["snapshot"] = snapshot;
        }
        if *state != next {
            *state = next.clone();
            (self.emit)("state", next);
        }
    }
    pub async fn close(&self) -> Result<(), RuntimeError> {
        let _close = self.close.lock().await;
        self.stop.cancel();
        let _startup = self.startup.lock().await;
        if let Some(poll) = self.poll.lock().await.take() {
            let _ = poll.await;
        }
        let expected = self.peer.lock().await.clone();
        if let Some(expected) = expected {
            if let Err(error) =
                stop_original(&self.options, &self.launch.executable, &expected).await
            {
                self.publish("stopFailed", None);
                return Err(error);
            }
        }
        if let Some(child) = self.child.lock().unwrap().as_mut() {
            let _ = child.try_wait();
        }
        Ok(())
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}
pub fn same_path(left: &Path, right: &Path) -> bool {
    match (dunce::canonicalize(left), dunce::canonicalize(right)) {
        (Ok(left), Ok(right)) => {
            if cfg!(windows) {
                left.to_string_lossy()
                    .eq_ignore_ascii_case(&right.to_string_lossy())
            } else {
                left == right
            }
        }
        _ => false,
    }
}
pub async fn status(
    options: &Options,
    executable: &Path,
    expected: Option<&Identity>,
) -> Result<(Identity, bool), RuntimeError> {
    status_for_build(options, executable, expected, service::runner::build_tag()).await
}
pub async fn status_for_build(
    options: &Options,
    executable: &Path,
    expected: Option<&Identity>,
    build: &str,
) -> Result<(Identity, bool), RuntimeError> {
    let (line, identity) = control::exchange(
        control::address(),
        "NATIVE\n",
        512,
        Duration::from_secs(1),
        executable,
        expected,
    )
    .await?;
    let fields = line.split_whitespace().collect::<Vec<_>>();
    if fields.len() != 6
        || fields[0] != "NATIVE"
        || fields[1] != "1"
        || fields[2] != identity.pid.to_string()
        || fields[4] != service::runner::settings_tag(&options.settings)
        || fields[5] != build
    {
        return Err(RuntimeError::StorageConflict);
    }
    Ok((identity, fields[3] == "ready"))
}
pub async fn stop_service(
    options: &Options,
    executable: &Path,
    expected: &Identity,
) -> Result<(), RuntimeError> {
    let original = match Peer::lookup(expected.pid)? {
        Some(peer) if peer.identity == *expected => peer,
        _ => return Ok(()),
    };
    stop_original(options, executable, &original).await
}
async fn stop_original(
    options: &Options,
    executable: &Path,
    original: &Peer,
) -> Result<(), RuntimeError> {
    let expected = &original.identity;
    if original.exited()? {
        return Ok(());
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut sent = false;
    loop {
        if original.exited()? {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(RuntimeError::Unavailable);
        }
        if !sent && status(options, executable, Some(expected)).await.is_ok() {
            sent = true;
            let _ = control::exchange(
                control::address(),
                &format!("STOP {}\n", expected.pid),
                128,
                Duration::from_secs(5),
                executable,
                Some(expected),
            )
            .await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
