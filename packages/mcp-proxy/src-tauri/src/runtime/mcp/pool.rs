use super::{
    client::{Client, Handler, Limits, Tool},
    codec::Document,
    transport,
};
use crate::RuntimeError;
use futures_util::{stream::FuturesUnordered, StreamExt};
use rand_core::{OsRng, RngCore};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, RwLock,
    },
};
use tokio::sync::{watch, Mutex};
use tokio_util::sync::CancellationToken;
pub struct Pin {
    pub service: String,
    pub name: String,
    pub incarnation: String,
    pub descriptor: String,
}
#[derive(Clone, Default)]
struct Metadata {
    incarnation: String,
    tools: Vec<Tool>,
    info: Option<String>,
    instructions: Option<String>,
}
struct Slot {
    config: Value,
    client: Mutex<Option<Client>>,
    metadata: RwLock<Metadata>,
    live: AtomicBool,
    paused: AtomicBool,
    stop: CancellationToken,
}
struct CallGuard {
    slot: Arc<Slot>,
    stop: CancellationToken,
    armed: bool,
}
impl Drop for CallGuard {
    fn drop(&mut self) {
        if self.armed {
            self.slot.live.store(false, Ordering::SeqCst);
            self.stop.cancel();
        }
    }
}
pub struct Pool {
    slots: RwLock<BTreeMap<String, Arc<Slot>>>,
    retiring: Mutex<Vec<Arc<Slot>>>,
    change: Mutex<()>,
    limits: Limits,
    excluded: RwLock<Vec<String>>,
    inherited: RwLock<BTreeMap<String, String>>,
    stop: CancellationToken,
    catalog: watch::Sender<String>,
}
pub fn unique() -> String {
    format!("{:016x}{:016x}", OsRng.next_u64(), OsRng.next_u64())
}
impl Pool {
    pub async fn open(
        services: &[Value],
        limits: Limits,
        excluded: Vec<String>,
    ) -> Result<Arc<Self>, RuntimeError> {
        Self::open_cancellable(services, limits, excluded, CancellationToken::new()).await
    }
    pub async fn open_cancellable(
        services: &[Value],
        limits: Limits,
        excluded: Vec<String>,
        stop: CancellationToken,
    ) -> Result<Arc<Self>, RuntimeError> {
        validate_exclusions(&excluded)?;
        if services.len() > 32 {
            return Err(RuntimeError::Unavailable);
        }
        let mut aliases = HashSet::new();
        if !services.iter().all(|config| {
            config["service"]
                .as_str()
                .is_some_and(|alias| !alias.is_empty() && aliases.insert(alias.to_owned()))
        }) {
            return Err(RuntimeError::InvalidSettings);
        }
        let (catalog, _) = watch::channel(String::new());
        let pool = Arc::new(Self {
            slots: RwLock::new(BTreeMap::new()),
            retiring: Mutex::new(Vec::new()),
            change: Mutex::new(()),
            limits,
            excluded: RwLock::new(excluded.clone()),
            inherited: RwLock::new(transport::environment(&excluded)),
            stop: stop.child_token(),
            catalog,
        });
        let mut jobs = FuturesUnordered::new();
        for config in services {
            let config = config.clone();
            let limits = pool.limits.clone();
            let excluded = excluded.clone();
            let stop = pool.stop.child_token();
            jobs.push(async move {
                let slot = Arc::new(Slot::new(config, stop));
                // Saved services remain manageable and retryable if negotiation fails.
                let mut client = slot.client.lock().await;
                let _ = slot.connect(&mut client, limits, &excluded).await;
                drop(client);
                slot
            });
        }
        while let Some(slot) = jobs.next().await {
            let alias = slot.config["service"]
                .as_str()
                .expect("validated alias")
                .to_owned();
            pool.slots.write().unwrap().insert(alias, slot);
        }
        if pool.stop.is_cancelled() {
            pool.close().await?;
            return Err(RuntimeError::Cancelled);
        }
        if let Err(error) = pool.publish() {
            pool.close().await?;
            return Err(error);
        }
        Ok(pool)
    }
    pub fn catalog(&self) -> String {
        self.catalog.borrow().clone()
    }
    pub fn subscribe(&self) -> watch::Receiver<String> {
        self.catalog.subscribe()
    }
    pub fn pin(catalog: &str, service: &str, name: &str) -> Result<Pin, RuntimeError> {
        let frame = Document::parse(catalog, 1048576)?;
        let entries = Document::parse(
            &frame.field("services").ok_or(RuntimeError::Unavailable)?,
            1048576,
        )?;
        let mut incarnation = None;
        for entry in entries.elements() {
            let entry = Document::parse(&entry, 1048576)?;
            if entry.text("service") == Some(service) {
                incarnation = entry.text("incarnation").map(str::to_owned);
                break;
            }
        }
        let tools = Document::parse(
            &frame.field("tools").ok_or(RuntimeError::Unavailable)?,
            1048576,
        )?;
        for tool in tools.elements() {
            let tool = Document::parse(&tool, 1048576)?;
            if tool.text("service") == Some(service) && tool.field("name").as_deref() == Some(name)
            {
                return Ok(Pin {
                    service: service.into(),
                    name: name.into(),
                    incarnation: incarnation.ok_or(RuntimeError::Unavailable)?,
                    descriptor: tool.raw(),
                });
            }
        }
        Err(RuntimeError::Unavailable)
    }
    pub fn matches(&self, pin: &Pin) -> bool {
        let slot = { self.slots.read().unwrap().get(&pin.service).cloned() };
        slot.is_some_and(|slot| {
            !self.stop.is_cancelled()
                && !slot.stop.is_cancelled()
                && !slot.paused.load(Ordering::SeqCst)
                && slot.live.load(Ordering::SeqCst)
                && {
                    let metadata = slot.metadata.read().unwrap();
                    metadata.incarnation == pin.incarnation
                        && metadata.tools.iter().any(|tool| {
                            tool.name == pin.name
                                && scoped(&tool.descriptor, &pin.service, self.limits.frame)
                                    .is_ok_and(|raw| raw == pin.descriptor)
                        })
                }
        })
    }
    pub async fn call(
        &self,
        pin: &Pin,
        args: &str,
        handler: Handler,
        stop: CancellationToken,
    ) -> Result<String, RuntimeError> {
        if !self.matches(pin) {
            return Err(RuntimeError::Unavailable);
        }
        let slot = { self.slots.read().unwrap().get(&pin.service).cloned() }
            .ok_or(RuntimeError::Unavailable)?;
        let mut client = tokio::select! {_=stop.cancelled()=>return Err(RuntimeError::Cancelled),_=slot.stop.cancelled()=>return Err(RuntimeError::Unavailable),client=slot.client.lock()=>client};
        let client = client.as_mut().ok_or(RuntimeError::Unavailable)?;
        if !self.matches(pin) {
            return Err(RuntimeError::Unavailable);
        }
        if !client.connected() {
            slot.live.store(false, Ordering::SeqCst);
            return Err(RuntimeError::Unavailable);
        }
        if stop.is_cancelled() {
            return Err(RuntimeError::Cancelled);
        }
        let operation_stop = stop.child_token();
        let work_stop = operation_stop.clone();
        let mut guard = CallGuard {
            slot: slot.clone(),
            stop: operation_stop.clone(),
            armed: true,
        };
        let call = client.call(&pin.name, args, handler, work_stop);
        tokio::pin!(call);
        let result = tokio::select! {result=&mut call=>result,_=slot.stop.cancelled()=>{operation_stop.cancel();call.as_mut().await}};
        guard.armed = false;
        // The serving lane is still held until cancellation quarantine has really joined.
        if result.is_err() {
            slot.live.store(false, Ordering::SeqCst);
        }
        result.map_err(|error| {
            if stop.is_cancelled()
                || slot.stop.is_cancelled()
                || matches!(error, RuntimeError::Network | RuntimeError::Cancelled)
            {
                RuntimeError::Unknown
            } else {
                error
            }
        })
    }
    pub async fn add(&self, config: Value) -> Result<(), RuntimeError> {
        let _change = self.change.lock().await;
        let alias = config["service"]
            .as_str()
            .ok_or(RuntimeError::InvalidSettings)?
            .to_owned();
        if self
            .retiring
            .lock()
            .await
            .iter()
            .any(|slot| slot.config["service"] == alias)
        {
            return Err(RuntimeError::Unavailable);
        }
        if self.stop.is_cancelled()
            || self.slots.read().unwrap().contains_key(&alias)
            || self.slots.read().unwrap().len() >= 32
        {
            return Err(RuntimeError::Unavailable);
        }
        let excluded = self.excluded.read().unwrap().clone();
        let slot = Arc::new(Slot::new(config, self.stop.child_token()));
        let mut client = slot.client.lock().await;
        if let Err(error) = slot
            .connect(&mut client, self.limits.clone(), &excluded)
            .await
        {
            if client.is_some() {
                self.retiring.lock().await.push(slot.clone());
            }
            return Err(error);
        }
        drop(client);
        self.slots
            .write()
            .unwrap()
            .insert(alias.clone(), slot.clone());
        if let Err(error) = self.publish() {
            self.slots.write().unwrap().remove(&alias);
            slot.stop.cancel();
            self.retire(slot).await?;
            return Err(error);
        }
        Ok(())
    }
    pub fn pause(&self, alias: &str, paused: bool) -> Result<(), RuntimeError> {
        let slot =
            { self.slots.read().unwrap().get(alias).cloned() }.ok_or(RuntimeError::Unavailable)?;
        slot.paused.store(paused, Ordering::SeqCst);
        Ok(())
    }
    pub async fn remove(&self, alias: &str) -> Result<(), RuntimeError> {
        let _change = self.change.lock().await;
        let slot = self
            .slots
            .write()
            .unwrap()
            .remove(alias)
            .ok_or(RuntimeError::Unavailable)?;
        slot.paused.store(true, Ordering::SeqCst);
        slot.stop.cancel();
        slot.live.store(false, Ordering::SeqCst);
        self.publish()?;
        self.retire(slot).await
    }
    async fn retire(&self, slot: Arc<Slot>) -> Result<(), RuntimeError> {
        self.retiring.lock().await.push(slot.clone());
        slot.close().await?;
        self.retiring
            .lock()
            .await
            .retain(|old| !Arc::ptr_eq(old, &slot));
        Ok(())
    }
    pub fn set_exclusions(&self, references: Vec<String>) -> Result<(), RuntimeError> {
        validate_exclusions(&references)?;
        let mut inherited = self.inherited.write().unwrap();
        let blocked = references
            .iter()
            .map(|s| s.to_uppercase())
            .collect::<HashSet<_>>();
        if !self.slots.read().unwrap().is_empty()
            && inherited
                .keys()
                .any(|k| blocked.contains(&k.to_uppercase()))
        {
            return Err(RuntimeError::RestartRequired);
        }
        inherited.retain(|k, _| !blocked.contains(&k.to_uppercase()));
        *self.excluded.write().unwrap() = references;
        Ok(())
    }
    pub async fn recover(&self) -> Result<bool, RuntimeError> {
        if self.stop.is_cancelled() {
            return Err(RuntimeError::Cancelled);
        }
        let slots = self
            .slots
            .read()
            .unwrap()
            .values()
            .cloned()
            .collect::<Vec<_>>();
        let mut changed = false;
        let mut failure = None;
        for slot in slots {
            // Let a queued management operation run between individual connection attempts.
            let _change = self.change.lock().await;
            if slot.paused.load(Ordering::SeqCst) || slot.stop.is_cancelled() {
                continue;
            }
            let Ok(mut client) = slot.client.try_lock() else {
                continue;
            };
            if client.as_ref().is_some_and(Client::connected) && slot.live.load(Ordering::SeqCst) {
                continue;
            }
            let excluded = self.excluded.read().unwrap().clone();
            if slot
                .connect(&mut client, self.limits.clone(), &excluded)
                .await
                .is_ok()
            {
                if let Err(error) = self.publish() {
                    slot.live.store(false, Ordering::SeqCst);
                    drop(client);
                    failure.get_or_insert(slot.close().await.err().unwrap_or(error));
                    continue;
                }
                changed = true;
            }
        }
        failure.map_or(Ok(changed), Err)
    }
    pub fn states(&self) -> Vec<Value> {
        self.slots.read().unwrap().iter().map(|(alias,slot)|{
            let connected=slot.client.try_lock().map(|client|client.as_ref().is_some_and(Client::connected)).unwrap_or(slot.live.load(Ordering::SeqCst));
            serde_json::json!({"service":alias,"transport":slot.config["transport"],"ready":connected&&slot.live.load(Ordering::SeqCst)&&!slot.paused.load(Ordering::SeqCst)&&!slot.stop.is_cancelled()})
        }).collect()
    }
    pub async fn close(&self) -> Result<(), RuntimeError> {
        self.stop.cancel();
        let _change = self.change.lock().await;
        let mut slots = self
            .slots
            .read()
            .unwrap()
            .values()
            .cloned()
            .collect::<Vec<_>>();
        slots.extend(self.retiring.lock().await.iter().cloned());
        for slot in &slots {
            slot.stop.cancel();
            slot.live.store(false, Ordering::SeqCst);
        }
        let mut jobs = FuturesUnordered::new();
        for slot in slots {
            jobs.push(async move { slot.close().await });
        }
        let mut failed = None;
        while let Some(result) = jobs.next().await {
            if let Err(error) = result {
                failed = Some(error);
            }
        }
        if let Some(error) = failed {
            return Err(error);
        }
        self.slots.write().unwrap().clear();
        self.retiring.lock().await.clear();
        Ok(())
    }
    fn publish(&self) -> Result<(), RuntimeError> {
        let mut services = Vec::new();
        let mut tools = Vec::new();
        for (alias, slot) in self.slots.read().unwrap().iter() {
            if slot.paused.load(Ordering::SeqCst) || !slot.live.load(Ordering::SeqCst) {
                continue;
            }
            let metadata = slot.metadata.read().unwrap();
            let roots = slot.config["roots"]
                .as_array()
                .map(|roots| {
                    roots
                        .iter()
                        .map(|root| {
                            url::Url::from_file_path(root.as_str().unwrap_or(""))
                                .map(|url| url.to_string())
                                .map_err(|_| RuntimeError::Downstream)
                        })
                        .collect::<Result<Vec<_>, _>>()
                })
                .transpose()?
                .unwrap_or_default();
            let mut entry=Document::parse(&serde_json::json!({"service":alias,"incarnation":metadata.incarnation,"directory":slot.config["cwd"],"roots":roots}).to_string(),self.limits.frame)?;
            if let Some(info) = &metadata.info {
                entry = entry.set("serverInfo", info)?;
            }
            if let Some(instructions) = &metadata.instructions {
                entry = entry.set("instructions", instructions)?;
            }
            services.push(entry.raw());
            for tool in &metadata.tools {
                tools.push(scoped(&tool.descriptor, alias, self.limits.frame)?);
            }
        }
        let raw = format!(
            "{{\"v\":1,\"kind\":\"catalog\",\"revision\":\"{}\",\"services\":[{}],\"tools\":[{}]}}",
            unique(),
            services.join(","),
            tools.join(",")
        );
        let admitted = crate::wire::decode_frame(&raw, self.limits.frame)?;
        self.catalog.send_replace(admitted.canonical_json());
        Ok(())
    }
}
fn metadata(client: &Client) -> Metadata {
    Metadata {
        incarnation: unique(),
        tools: client.tools.clone(),
        info: client.info.clone(),
        instructions: client.instructions.clone(),
    }
}
impl Slot {
    fn new(config: Value, stop: CancellationToken) -> Self {
        Self {
            config,
            client: Mutex::new(None),
            metadata: RwLock::new(Metadata::default()),
            live: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            stop,
        }
    }
    async fn connect(
        &self,
        client: &mut Option<Client>,
        limits: Limits,
        excluded: &[String],
    ) -> Result<(), RuntimeError> {
        self.live.store(false, Ordering::SeqCst);
        let admitted = Client::open_into(
            client,
            &self.config,
            limits,
            excluded,
            self.stop.child_token(),
        )
        .await?;
        *self.metadata.write().unwrap() = metadata(admitted);
        self.live.store(true, Ordering::SeqCst);
        Ok(())
    }
    async fn close(&self) -> Result<(), RuntimeError> {
        let mut client = self.client.lock().await;
        if let Some(owned) = client.as_mut() {
            owned.close().await?;
            *client = None;
        }
        Ok(())
    }
}
fn scoped(tool: &str, alias: &str, limit: usize) -> Result<String, RuntimeError> {
    Ok(Document::parse(tool, limit)?
        .set(
            "service",
            &serde_json::to_string(alias).map_err(|_| RuntimeError::Downstream)?,
        )?
        .clean_records()
        .raw())
}
fn validate_exclusions(references: &[String]) -> Result<(), RuntimeError> {
    let protected = if cfg!(windows) {
        vec![
            "APPDATA",
            "HOMEDRIVE",
            "HOMEPATH",
            "LOCALAPPDATA",
            "PATH",
            "PROCESSOR_ARCHITECTURE",
            "SYSTEMDRIVE",
            "SYSTEMROOT",
            "TEMP",
            "USERNAME",
            "USERPROFILE",
            "PROGRAMFILES",
        ]
    } else {
        vec!["HOME", "LOGNAME", "PATH", "SHELL", "TERM", "USER"]
    };
    if references.iter().any(|reference| {
        protected
            .iter()
            .any(|name| reference.eq_ignore_ascii_case(name))
    }) {
        return Err(RuntimeError::InvalidSettings);
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::FutureExt;
    #[tokio::test]
    async fn saved_service_recovers_when_its_program_becomes_available() {
        let fixture = crate::storage::tests::Fixture::new();
        let script = fixture.path().join("restored.mjs");
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let config = serde_json::json!({
            "service":"restored", "transport":"stdio",
            "command":std::env::var("MCP_PROXY_TEST_NODE").unwrap_or_else(|_|"node".into()),
            "args":[script], "cwd":root, "roots":[root], "env":{}
        });
        let pool = Pool::open(&[config], Limits::default(), vec![])
            .await
            .unwrap();
        assert_eq!(pool.states()[0]["ready"], false);
        std::fs::copy(root.join("tests/local/fixtures/files.mjs"), script).unwrap();
        assert!(pool.recover().await.unwrap());
        assert_eq!(pool.states()[0]["ready"], true);
        assert!(Pool::pin(&pool.catalog(), "restored", "\"pid\"").is_ok());
        pool.close().await.unwrap();
    }

    #[tokio::test]
    async fn a_recovery_that_cannot_publish_does_not_block_another_service() {
        let fixture = crate::storage::tests::Fixture::new();
        let script = fixture.path().join("restored.mjs");
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let regular = serde_json::json!({
            "service":"regular", "transport":"stdio", "args":[script], "cwd":root, "roots":[root], "env":{},
            "command":std::env::var("MCP_PROXY_TEST_NODE").unwrap_or_else(|_|"node".into())
        });
        let mut many_roots = regular.clone();
        many_roots["service"] = "many-roots".into();
        many_roots["roots"] = serde_json::json!((0..160)
            .map(|i| root.join(format!("workspace-{i}")))
            .collect::<Vec<_>>());
        let pool = Pool::open(
            &[many_roots, regular],
            Limits {
                frame: 8192,
                ..Limits::default()
            },
            vec![],
        )
        .await
        .unwrap();
        std::fs::copy(root.join("tests/local/fixtures/files.mjs"), script).unwrap();
        let result = pool.recover().await;
        let states = pool.states();
        let catalog: Value = serde_json::from_str(&pool.catalog()).unwrap();
        pool.close().await.unwrap();
        assert_eq!(result.unwrap_err(), RuntimeError::TooLarge);
        assert_eq!(states[0]["ready"], false);
        assert_eq!(states[1]["ready"], true);
        assert_eq!(catalog["services"].as_array().unwrap().len(), 1);
        assert_eq!(catalog["services"][0]["service"], "regular");
    }

    #[tokio::test]
    async fn rejecting_a_queued_call_during_a_remove_does_not_retire_the_client() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let config = serde_json::json!({
            "service":"fixture", "transport":"stdio",
            "command":std::env::var("MCP_PROXY_TEST_NODE").unwrap_or_else(|_|"node".into()),
            "args":[root.join("tests/local/fixtures/files.mjs")], "cwd":root, "roots":[root], "env":{}
        });
        let pool = Pool::open(&[config], Limits::default(), vec![])
            .await
            .unwrap();
        let pin = Pool::pin(&pool.catalog(), "fixture", "\"pid\"").unwrap();
        let slot = pool.slots.read().unwrap()["fixture"].clone();
        let occupied = slot.client.lock().await;
        let handler: Handler = Arc::new(|_| async { Err(RuntimeError::Downstream) }.boxed());
        let call = pool.call(&pin, "{}", handler.clone(), CancellationToken::new());
        tokio::pin!(call);
        assert!(futures_util::poll!(&mut call).is_pending());
        pool.pause("fixture", true).unwrap();
        drop(occupied);
        assert_eq!(call.await.unwrap_err(), RuntimeError::Unavailable);
        // A failed settings commit resumes the same client and its original catalog.
        pool.pause("fixture", false).unwrap();
        let resumed = pool
            .call(&pin, "{}", handler, CancellationToken::new())
            .await;
        pool.close().await.unwrap();
        assert!(resumed.unwrap().contains("pid"));
    }

    #[tokio::test]
    async fn retired_incarnation_cannot_call_a_reused_service_alias() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let config = serde_json::json!({"service":"fixture","transport":"stdio","command":std::env::var("MCP_PROXY_TEST_NODE").unwrap_or_else(|_|"node".into()),"args":[root.join("tests/local/fixtures/files.mjs")],"cwd":root,"roots":[root],"env":{}});
        let pool = Pool::open(std::slice::from_ref(&config), Limits::default(), vec![])
            .await
            .unwrap();
        let catalog = pool.catalog();
        crate::wire::decode_frame(&catalog, 1048576).unwrap();
        let pin = Pool::pin(&catalog, "fixture", "\"pid\"").unwrap();
        let handler: Handler = Arc::new(|_| async { Err(RuntimeError::Downstream) }.boxed());
        let result = pool
            .call(&pin, "{}", handler.clone(), CancellationToken::new())
            .await
            .unwrap();
        assert!(result.contains("pid"));
        pool.remove("fixture").await.unwrap();
        pool.add(config).await.unwrap();
        assert!(pool
            .call(&pin, "{}", handler.clone(), CancellationToken::new())
            .await
            .is_err());
        let current = Pool::pin(&pool.catalog(), "fixture", "\"pid\"").unwrap();
        assert_ne!(pin.incarnation, current.incarnation);
        assert!(pool
            .call(&current, "{}", handler, CancellationToken::new())
            .await
            .is_ok());
        pool.close().await.unwrap();
    }
}
