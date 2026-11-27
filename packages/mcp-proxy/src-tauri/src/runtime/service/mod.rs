//! Long-lived native service state; no JavaScript or DSH profile is loaded.
use crate::RuntimeError;
use crate::{
    mcp::{client::Limits, pool::Pool},
    remote::channel::Channel,
    settings,
    stores::{CredentialStore, SettingsDefaults, SettingsStore},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Mutex as SyncMutex, RwLock},
    time::Duration,
};
use std::{path::PathBuf, sync::Arc};
use tokio::{
    sync::{oneshot, Mutex},
    task::JoinSet,
    time::Instant,
};
use tokio_util::sync::CancellationToken;
mod credentials;
mod pair;
mod presets;
pub mod runner;
pub(super) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, RuntimeError> + Send + 'static,
) -> Result<T, RuntimeError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| RuntimeError::Unavailable)?
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Options {
    #[serde(default)]
    pub legacy_home: Option<PathBuf>,
    pub settings: PathBuf,
    pub data: PathBuf,
    pub workspace: PathBuf,
    pub resources: Option<PathBuf>,
    pub cwd: PathBuf,
}
impl Options {
    pub(crate) fn legacy_home(&self) -> Result<PathBuf, RuntimeError> {
        let home = self.legacy_home.clone().unwrap_or(self.data.join("dsh"));
        if !home.is_absolute() {
            return Err(RuntimeError::InvalidSettings);
        }
        Ok(PathBuf::from(settings::resolve_path(
            &self.cwd,
            home.to_str().ok_or(RuntimeError::InvalidSettings)?,
        )?))
    }
}
struct Record {
    spec: Value,
    state: RwLock<&'static str>,
    stop: CancellationToken,
    channel: Mutex<Option<Arc<Channel>>>,
    worker: Mutex<Option<tokio::task::JoinHandle<()>>>,
}
struct Activation {
    origin: String,
    stop: CancellationToken,
    expires: Instant,
    failed: bool,
    complete: bool,
}
pub struct Runtime {
    options: Options,
    store: Arc<SettingsStore>,
    credentials: Arc<credentials::Credentials>,
    config: RwLock<Value>,
    pub pool: Arc<Pool>,
    stop: CancellationToken,
    records: SyncMutex<BTreeMap<String, Arc<Record>>>,
    mutation: Mutex<()>,
    work: Mutex<JoinSet<()>>,
    recovery: Mutex<Option<tokio::task::JoinHandle<()>>>,
    activations: SyncMutex<HashMap<String, Activation>>,
    intents: SyncMutex<HashMap<String, u64>>,
    queues: SyncMutex<HashMap<String, Arc<Mutex<()>>>>,
}
impl Runtime {
    pub async fn open(
        options: Options,
        stop: CancellationToken,
    ) -> Result<Arc<Self>, RuntimeError> {
        let stop = stop.child_token();
        let defaults = SettingsDefaults {
            directory: options.workspace.clone(),
            identity_file: options.data.join("identity.yaml"),
            legacy_identity_ref: "MCP_PROXY_INSTALLATION_KEY".into(),
        };
        let filename = options.settings.clone();
        let store = Arc::new(
            blocking(move || SettingsStore::open(&filename, &defaults, Duration::from_secs(5)))
                .await?,
        );
        if let Some(resources) = options.resources.clone() {
            let data = options.data.clone();
            let store = store.clone();
            blocking(move || presets::apply(&resources, &data, &store)).await?;
        }
        let reader = store.clone();
        let config = blocking(move || reader.read()).await?;
        let identity = PathBuf::from(
            config["identityFile"]
                .as_str()
                .ok_or(RuntimeError::InvalidSettings)?,
        );
        let credentials = Arc::new(credentials::Credentials {
            store: CredentialStore::new(identity, Duration::from_secs(5)),
            fallback: vec![
                options.cwd.join(".env"),
                options.legacy_home()?.join(".env"),
            ],
        });
        let pool = Pool::open_cancellable(
            config["services"]
                .as_array()
                .ok_or(RuntimeError::InvalidSettings)?,
            Limits::default(),
            references(&config),
            stop.child_token(),
        )
        .await?;
        let runtime = Arc::new(Self {
            options,
            store,
            credentials,
            config: RwLock::new(config),
            pool: pool.clone(),
            stop,
            records: SyncMutex::new(BTreeMap::new()),
            mutation: Mutex::new(()),
            work: Mutex::new(JoinSet::new()),
            recovery: Mutex::new(None),
            activations: SyncMutex::new(HashMap::new()),
            intents: SyncMutex::new(HashMap::new()),
            queues: SyncMutex::new(HashMap::new()),
        });
        if let Err(error) = runtime.reconcile().await {
            runtime.close().await?;
            return Err(error);
        }
        let token = runtime.stop.clone();
        let recover = tokio::spawn(async move {
            loop {
                tokio::select! {_=token.cancelled()=>break,_=tokio::time::sleep(Duration::from_secs(1))=>{let _=pool.recover().await;}}
            }
        });
        *runtime.recovery.lock().await = Some(recover);
        Ok(runtime)
    }
    pub fn snapshot(&self) -> Value {
        let config = self.config.read().unwrap();
        let records = self.records.lock().unwrap();
        let servers = config["servers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|server| {
                let state = records
                    .get(server["id"].as_str().unwrap())
                    .map(|record| *record.state.read().unwrap())
                    .unwrap_or("connecting");
                serde_json::json!({"id":server["id"],"origin":server["origin"],"state":state})
            })
            .collect::<Vec<_>>();
        let states = self.pool.states();
        let services=config["services"].as_array().unwrap().iter().map(|service|states.iter().find(|state|state["service"]==service["service"]).cloned().unwrap_or_else(||serde_json::json!({"service":service["service"],"transport":service["transport"],"ready":false}))).collect::<Vec<_>>();
        serde_json::json!({"version":2,"pid":std::process::id(),"directory":config["directory"],"settingsFile":self.options.settings,"servers":servers,"services":services})
    }
    pub async fn manage(self: &Arc<Self>, command: Value) -> Value {
        if !valid_command(&command) {
            return serde_json::json!({"ok":false,"code":"invalid-request"});
        }
        if command["kind"] == "snapshot" {
            return serde_json::json!({"ok":true,"snapshot":self.snapshot()});
        }
        if self.stop.is_cancelled() {
            return serde_json::json!({"ok":false,"code":"operation-failed"});
        }
        let pairing = command["kind"] == "activate";
        let (reply, receive) = oneshot::channel();
        let runtime = self.clone();
        let mut work = self.work.lock().await;
        while work.try_join_next().is_some() {}
        if work.len() >= 64 {
            return serde_json::json!({"ok":false,"code":"operation-failed"});
        }
        work.spawn(async move{let result=runtime.execute(command).await;let response=match result{Ok(())=>serde_json::json!({"ok":true,"snapshot":runtime.snapshot()}),Err(error)=>serde_json::json!({"ok":false,"code":if error==RuntimeError::RestartRequired{"restart-required"}else if pairing{"pairing-failed"}else{"operation-failed"}})};let _=reply.send(response);});
        drop(work);
        receive
            .await
            .unwrap_or_else(|_| serde_json::json!({"ok":false,"code":"operation-failed"}))
    }
    async fn execute(self: &Arc<Self>, command: Value) -> Result<(), RuntimeError> {
        match command["kind"].as_str().unwrap() {
            "add-mcp" => self.add(command["service"].clone()).await,
            "remove-mcp" => self.remove(command["service"].as_str().unwrap()).await,
            "disconnect" => self.disconnect(command["id"].as_str().unwrap()).await,
            "activate" => {
                self.activate(crate::activation::parse_activation(
                    command["uri"].as_str().unwrap(),
                )?)
                .await
            }
            _ => Err(RuntimeError::InvalidFrame),
        }
    }
    async fn commit(&self, old: Value, next: Value) -> Result<(), RuntimeError> {
        if self.stop.is_cancelled() {
            return Err(RuntimeError::Cancelled);
        }
        let store = self.store.clone();
        let stop = self.stop.clone();
        let committed = blocking(move || {
            store.update(|current| {
                if stop.is_cancelled() {
                    return Err(RuntimeError::Cancelled);
                }
                if current != old {
                    return Err(RuntimeError::StorageConflict);
                }
                Ok(next)
            })
        })
        .await?;
        *self.config.write().unwrap() = committed;
        Ok(())
    }
    async fn add(&self, input: Value) -> Result<(), RuntimeError> {
        let _change = self.mutation.lock().await;
        let old = self.config.read().unwrap().clone();
        let mut candidate = old.clone();
        candidate["services"].as_array_mut().unwrap().push(input);
        let next = settings::resolve_settings(&candidate, self.store.filename().parent().unwrap())?;
        let added = next["services"].as_array().unwrap().last().unwrap().clone();
        let alias = added["service"].as_str().unwrap().to_owned();
        self.pool.add(added).await?;
        if let Err(error) = self.commit(old, next).await {
            self.pool.remove(&alias).await?;
            return Err(error);
        }
        Ok(())
    }
    async fn remove(&self, alias: &str) -> Result<(), RuntimeError> {
        let _change = self.mutation.lock().await;
        let old = self.config.read().unwrap().clone();
        if !old["services"]
            .as_array()
            .unwrap()
            .iter()
            .any(|service| service["service"] == alias)
        {
            return Err(RuntimeError::Unavailable);
        }
        let mut next = old.clone();
        next["services"]
            .as_array_mut()
            .unwrap()
            .retain(|service| service["service"] != alias);
        self.pool.pause(alias, true)?;
        if let Err(error) = self.commit(old, next).await {
            self.pool.pause(alias, false)?;
            return Err(error);
        }
        self.pool.remove(alias).await
    }
    async fn disconnect(self: &Arc<Self>, id: &str) -> Result<(), RuntimeError> {
        let _change = self.mutation.lock().await;
        let old = self.config.read().unwrap().clone();
        let server = old["servers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == id)
            .ok_or(RuntimeError::Unavailable)?;
        let origin = server["origin"].as_str().unwrap().to_owned();
        *self
            .intents
            .lock()
            .unwrap()
            .entry(origin.clone())
            .or_default() += 1;
        for record in self.activations.lock().unwrap().values() {
            if record.origin == origin {
                record.stop.cancel();
            }
        }
        let mut next = old.clone();
        for server in next["servers"].as_array_mut().unwrap() {
            if server["id"] == id {
                server["enabled"] = false.into();
            }
        }
        self.commit(old, next).await?;
        self.reconcile().await
    }
    async fn reconcile(self: &Arc<Self>) -> Result<(), RuntimeError> {
        let desired = self.config.read().unwrap()["servers"]
            .as_array()
            .unwrap()
            .clone();
        let old = self
            .records
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, record)| !desired.iter().any(|spec| *spec == record.spec))
            .map(|(id, record)| (id.clone(), record.clone()))
            .collect::<Vec<_>>();
        for (id, record) in old {
            record.stop.cancel();
            if let Some(worker) = record.worker.lock().await.take() {
                let _ = worker.await;
            }
            self.records.lock().unwrap().remove(&id);
        }
        for spec in desired {
            let id = spec["id"].as_str().unwrap().to_owned();
            if self.records.lock().unwrap().contains_key(&id) {
                continue;
            }
            let enabled = spec["enabled"] == true;
            let record = Arc::new(Record {
                spec,
                state: RwLock::new(if enabled {
                    "connecting"
                } else {
                    "disconnected"
                }),
                stop: self.stop.child_token(),
                channel: Mutex::new(None),
                worker: Mutex::new(None),
            });
            self.records.lock().unwrap().insert(id, record.clone());
            if enabled {
                let credentials = self.credentials.clone();
                let pool = self.pool.clone();
                let work = record.clone();
                *record.worker.lock().await = Some(tokio::spawn(async move {
                    connection_loop(work, credentials, pool).await
                }));
            }
        }
        Ok(())
    }
    async fn activate(self: &Arc<Self>, activation: Value) -> Result<(), RuntimeError> {
        let current = self.config.read().unwrap().clone();
        let origin = if activation["kind"] == "legacy" {
            let legacy = current["servers"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|server| server["mode"] == "legacy")
                .collect::<Vec<_>>();
            if legacy.len() != 1 {
                return Err(RuntimeError::InvalidActivation);
            }
            legacy[0]["origin"].as_str().unwrap().to_owned()
        } else {
            activation["origin"]
                .as_str()
                .ok_or(RuntimeError::InvalidActivation)?
                .to_owned()
        };
        let key = serde_json::json!([origin, activation["requestId"]]).to_string();
        let token = self.stop.child_token();
        {
            let mut records = self.activations.lock().unwrap();
            records.retain(|_, record| {
                !record.complete && !record.failed || record.expires > Instant::now()
            });
            if let Some(record) = records.get(&key) {
                return if record.failed {
                    Err(RuntimeError::InvalidActivation)
                } else {
                    Ok(())
                };
            }
            if records.len() >= 4096 {
                return Err(RuntimeError::Unavailable);
            }
            records.insert(
                key.clone(),
                Activation {
                    origin: origin.clone(),
                    stop: token.clone(),
                    expires: Instant::now() + Duration::from_secs(300),
                    failed: false,
                    complete: false,
                },
            );
        }
        let epoch = *self.intents.lock().unwrap().get(&origin).unwrap_or(&0);
        let queue = self
            .queues
            .lock()
            .unwrap()
            .entry(origin.clone())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone();
        let result=async{
            let _queue=tokio::select!{_=token.cancelled()=>return Err(RuntimeError::Cancelled),queue=queue.lock()=>queue};
            self.assert_intent(&origin,epoch,&token)?;
            let known=self.config.read().unwrap()["servers"].as_array().unwrap().iter().find(|entry|entry["origin"]==origin).cloned();
            let legacy_connected=if let Some(known)=&known{let record=self.records.lock().unwrap().get(known["id"].as_str().unwrap()).cloned();record.is_some_and(|record|known["mode"]=="legacy"&&*record.state.read().unwrap()=="connected")}else{false};
            let server=if activation["kind"]=="legacy"||legacy_connected{let mut server=known.ok_or(RuntimeError::Unavailable)?;server["enabled"]=true.into();server}else{pair::redeem(self.credentials.clone(),activation.clone(),known,token.child_token()).await?};
            let id=server["id"].as_str().unwrap().to_owned();{
                let _change=self.mutation.lock().await;self.assert_intent(&origin,epoch,&token)?;
                let old=self.config.read().unwrap().clone();let mut next=old.clone();let previous=next["servers"].as_array().unwrap().iter().find(|entry|entry["origin"]==origin);
                if previous.is_some_and(|entry|entry["id"]!=server["id"]){return Err(RuntimeError::StorageConflict);}
                next["servers"].as_array_mut().unwrap().retain(|entry|entry["origin"]!=origin);next["servers"].as_array_mut().unwrap().push(server);
                if next["servers"].as_array().unwrap().len()>64{return Err(RuntimeError::Unavailable);}self.pool.set_exclusions(references(&next))?;self.commit(old,next).await?;self.reconcile().await?;
            }
            let deadline=Instant::now()+Duration::from_secs(60);
            loop{self.assert_intent(&origin,epoch,&token)?;let record=self.records.lock().unwrap().get(&id).cloned().ok_or(RuntimeError::Unavailable)?;
                if *record.state.read().unwrap()=="connected"{let channel=record.channel.lock().await.clone();if let Some(channel)=channel{self.assert_intent(&origin,epoch,&token)?;return channel.associate(activation["requestId"].as_str().unwrap()).await;}}
                if Instant::now()>=deadline{return Err(RuntimeError::Network);}tokio::select!{_=token.cancelled()=>return Err(RuntimeError::Cancelled),_=tokio::time::sleep(Duration::from_millis(50))=>{}}
            }
        }.await;
        if let Some(record) = self.activations.lock().unwrap().get_mut(&key) {
            record.complete = result.is_ok();
            record.failed = result.is_err();
        }
        // Last queued activation retires its origin lock; failed one-off origins
        // must not accumulate after the bounded duplicate cache expires.
        {
            let mut queues = self.queues.lock().unwrap();
            if Arc::strong_count(&queue) == 2 {
                queues.remove(&origin);
            }
        }
        result
    }
    fn assert_intent(
        &self,
        origin: &str,
        epoch: u64,
        stop: &CancellationToken,
    ) -> Result<(), RuntimeError> {
        if stop.is_cancelled()
            || self.stop.is_cancelled()
            || *self.intents.lock().unwrap().get(origin).unwrap_or(&0) != epoch
        {
            Err(RuntimeError::Cancelled)
        } else {
            Ok(())
        }
    }
    pub async fn close(&self) -> Result<(), RuntimeError> {
        self.stop.cancel();
        let records = self
            .records
            .lock()
            .unwrap()
            .values()
            .cloned()
            .collect::<Vec<_>>();
        for record in &records {
            record.stop.cancel();
        }
        let mut work = self.work.lock().await;
        while work.join_next().await.is_some() {}
        drop(work);
        for record in records {
            if let Some(worker) = record.worker.lock().await.take() {
                let _ = worker.await;
            }
        }
        if let Some(recovery) = self.recovery.lock().await.take() {
            let _ = recovery.await;
        }
        self.pool.close().await
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}
fn references(config: &Value) -> Vec<String> {
    config["servers"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|server| {
            [
                server["identityRef"].as_str(),
                server["credentialRef"].as_str(),
            ]
            .into_iter()
            .flatten()
            .map(str::to_owned)
        })
        .collect()
}
fn valid_command(command: &Value) -> bool {
    let Some(object) = command.as_object() else {
        return false;
    };
    let Some(kind) = command["kind"].as_str() else {
        return false;
    };
    let (field, valid) = match kind {
        "snapshot" => return object.len() == 1,
        "disconnect" => (
            "id",
            command["id"].as_str().is_some_and(|s| {
                !s.is_empty()
                    && s.len() <= 128
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            }),
        ),
        "add-mcp" => ("service", object.contains_key("service")),
        "remove-mcp" => (
            "service",
            command["service"].as_str().is_some_and(|s| {
                !s.is_empty()
                    && s.len() <= 32
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            }),
        ),
        "activate" => (
            "uri",
            command["uri"]
                .as_str()
                .is_some_and(|s| !s.is_empty() && s.len() <= 4096),
        ),
        _ => return false,
    };
    valid && object.len() == 2 && object.contains_key(field)
}
async fn connection_loop(
    record: Arc<Record>,
    credentials: Arc<credentials::Credentials>,
    pool: Arc<Pool>,
) {
    let mut first = true;
    while !record.stop.is_cancelled() {
        *record.state.write().unwrap() = if first { "connecting" } else { "reconnecting" };
        first = false;
        let spec = record.spec.clone();
        let resolver = credentials.clone();
        let admission = blocking(move || {
            let legacy = spec["mode"] == "legacy";
            let identity = resolver.identity(spec["identityRef"].as_str().unwrap(), legacy)?;
            let authorization = if legacy {
                format!(
                    "Bearer {}",
                    resolver
                        .resolve(spec["credentialRef"].as_str().unwrap())?
                        .ok_or(RuntimeError::Unavailable)?
                )
            } else {
                format!("Device {}", identity.endpoint_id())
            };
            Ok((identity, authorization))
        })
        .await;
        match admission {
            Ok((identity, authorization)) => match Channel::open(
                &record.spec,
                identity,
                authorization,
                pool.clone(),
                record.stop.child_token(),
            )
            .await
            {
                Ok(channel) => {
                    *record.channel.lock().await = Some(channel.clone());
                    *record.state.write().unwrap() = "connected";
                    tokio::select! {_=record.stop.cancelled()=>{},_=channel.closed()=>{}}
                    *record.state.write().unwrap() = "reconnecting";
                    let _ = channel.close().await;
                    record.channel.lock().await.take();
                }
                Err(_) => *record.state.write().unwrap() = "error",
            },
            Err(_) => *record.state.write().unwrap() = "error",
        }
        tokio::select! {_=record.stop.cancelled()=>break,_=tokio::time::sleep(Duration::from_secs(1))=>{}}
    }
    *record.state.write().unwrap() = "disconnected";
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn saved_offline_mcp_can_be_removed_while_healthy_services_keep_running() {
        let fixture = crate::storage::tests::Fixture::new();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .to_owned();
        let options = Options {
            legacy_home: None,
            settings: fixture.path().join("settings.json"),
            data: fixture.path().join("data"),
            workspace: fixture.path().join("workspace"),
            resources: None,
            cwd: root.clone(),
        };
        let runtime = Runtime::open(options.clone(), CancellationToken::new())
            .await
            .unwrap();
        let missing = serde_json::json!({"service":"offline","transport":"stdio","command":fixture.path().join("absent-program")});
        let healthy = serde_json::json!({"service":"healthy","transport":"stdio","command":std::env::var("MCP_PROXY_TEST_NODE").unwrap_or_else(|_|"node".into()),"args":[root.join("tests/local/fixtures/files.mjs")]});
        assert_eq!(
            runtime
                .manage(serde_json::json!({"kind":"add-mcp","service":missing}))
                .await["ok"],
            false
        );
        runtime.close().await.unwrap();
        runtime
            .store
            .update(|mut settings| {
                settings["services"] = serde_json::json!([missing, healthy]);
                Ok(settings)
            })
            .unwrap();
        let runtime = Runtime::open(options, CancellationToken::new())
            .await
            .unwrap();
        let snapshot = runtime.snapshot();
        assert_eq!(snapshot["services"][0]["ready"], false);
        assert_eq!(snapshot["services"][1]["ready"], true);
        let catalog: Value = serde_json::from_str(&runtime.pool.catalog()).unwrap();
        assert_eq!(catalog["services"].as_array().unwrap().len(), 1);
        assert_eq!(catalog["services"][0]["service"], "healthy");
        let removed = runtime
            .manage(serde_json::json!({"kind":"remove-mcp","service":"offline"}))
            .await;
        assert_eq!(removed["ok"], true);
        assert_eq!(removed["snapshot"]["services"][0]["ready"], true);
        assert_eq!(
            runtime.store.read().unwrap()["services"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        runtime.close().await.unwrap();
    }

    #[tokio::test]
    async fn actual_native_runtime_initializes_and_manages_a_shared_mcp_without_a_dsh_profile() {
        let fixture = crate::storage::tests::Fixture::new();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let options = Options {
            legacy_home: None,
            settings: fixture.path().join("settings.json"),
            data: fixture.path().join("data"),
            workspace: fixture.path().join("workspace"),
            resources: None,
            cwd: root.into(),
        };
        let runtime = Runtime::open(options.clone(), CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(runtime.snapshot()["version"], 2);
        assert_eq!(runtime.snapshot()["servers"], serde_json::json!([]));
        let command = serde_json::json!({"kind":"add-mcp","service":{"service":"fixture","transport":"stdio","command":std::env::var("MCP_PROXY_TEST_NODE").unwrap_or_else(|_|"node".into()),"args":[root.join("tests/local/fixtures/files.mjs")]}});
        let reply = runtime.manage(command).await;
        assert_eq!(reply["ok"], true);
        assert_eq!(runtime.snapshot()["services"][0]["ready"], true);
        assert_eq!(
            runtime
                .manage(serde_json::json!({"kind":"remove-mcp","service":"fixture"}))
                .await["ok"],
            true
        );
        assert_eq!(runtime.snapshot()["services"], serde_json::json!([]));
        assert!(!options
            .data
            .join("dsh/profiles/mcp-proxy/package.json")
            .exists());
        runtime.close().await.unwrap();
    }
}
