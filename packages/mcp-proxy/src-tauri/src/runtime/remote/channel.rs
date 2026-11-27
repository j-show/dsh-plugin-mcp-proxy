use super::network::{self, Socket};
use crate::{
    identity::InstallationIdentity,
    mcp::{
        client::{Callback, Handler},
        pool::{unique, Pool},
    },
    wire, RuntimeError,
};
use futures_util::{FutureExt, SinkExt, StreamExt};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinSet,
    time::Instant,
};
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;

const LIMIT: usize = 1048576;
struct CallbackPending {
    parent: String,
    reply: oneshot::Sender<Result<String, RuntimeError>>,
}
struct Invocation {
    fingerprint: String,
    stop: CancellationToken,
    reply: Option<String>,
}
struct RetainedCatalog {
    raw: String,
    accepted: bool,
}
#[derive(Default)]
struct Catalogs {
    retained: HashMap<String, RetainedCatalog>,
    order: VecDeque<String>,
    history: HashMap<String, String>,
    pending: HashMap<String, Instant>,
}
impl Catalogs {
    fn acknowledge(&mut self, revision: &str) -> bool {
        if self.pending.remove(revision).is_none() {
            return false;
        }
        if let Some(catalog) = self.retained.get_mut(revision) {
            catalog.accepted = true;
            return true;
        }
        false
    }
    fn confirmed(&self, revision: &str) -> Option<&str> {
        self.retained
            .get(revision)
            .filter(|catalog| catalog.accepted)
            .map(|catalog| catalog.raw.as_str())
    }
}
struct State {
    generation: String,
    stop: CancellationToken,
    out: mpsc::Sender<String>,
    callbacks: Mutex<HashMap<String, CallbackPending>>,
    callback_count: AtomicUsize,
    pool: Arc<Pool>,
}
pub struct Channel {
    state: Arc<State>,
    ended: CancellationToken,
    task: tokio::sync::Mutex<Option<tokio::task::JoinHandle<Result<(), RuntimeError>>>>,
    failure: Mutex<Option<RuntimeError>>,
}
impl Channel {
    pub async fn open(
        server: &Value,
        identity: Arc<InstallationIdentity>,
        authorization: String,
        pool: Arc<Pool>,
        parent: CancellationToken,
    ) -> Result<Arc<Self>, RuntimeError> {
        let origin = server["origin"]
            .as_str()
            .ok_or(RuntimeError::InvalidSettings)?;
        let path = server["upgradePath"]
            .as_str()
            .unwrap_or("/mcp-proxy/connect");
        if path.len() < 2
            || !path.starts_with('/')
            || !path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_-".contains(&b))
        {
            return Err(RuntimeError::InvalidSettings);
        }
        let stop = parent.child_token();
        let ca = server["caFile"].as_str().map(Path::new);
        let mut socket = network::connect(origin, path, &authorization, ca, LIMIT, &stop).await?;
        let admitted = async {
            let challenge = receive(&mut socket).await?;
            if challenge.string_field("kind") != Some("challenge") {
                return Err(RuntimeError::Network);
            }
            let generation = challenge
                .string_field("generation")
                .ok_or(RuntimeError::Network)?
                .to_owned();
            let proof = identity.registration(
                challenge.scalar_value().ok_or(RuntimeError::Network)?,
                origin,
            )?;
            socket
                .send(Message::Text(proof.to_string().into()))
                .await
                .map_err(|_| RuntimeError::Network)?;
            let ready = receive(&mut socket).await?;
            if ready.string_field("kind") != Some("ready")
                || ready.string_field("generation") != Some(&generation)
                || ready.string_field("endpointId") != Some(identity.endpoint_id())
            {
                return Err(RuntimeError::Network);
            }
            Ok(generation)
        };
        let generation = tokio::select! {_=stop.cancelled()=>return Err(RuntimeError::Cancelled),result=tokio::time::timeout(Duration::from_secs(10),admitted)=>result.map_err(|_|RuntimeError::Network)??};
        let (out, rx) = mpsc::channel(128);
        let ended = CancellationToken::new();
        let state = Arc::new(State {
            generation,
            stop,
            out,
            callbacks: Mutex::new(HashMap::new()),
            callback_count: AtomicUsize::new(0),
            pool,
        });
        let (ready_tx, ready_rx) = oneshot::channel();
        let task_state = state.clone();
        let done = ended.clone();
        let task = tokio::spawn(async move {
            let _ended = done.drop_guard();
            let _stop = task_state.stop.clone().drop_guard();
            run(socket, rx, task_state.clone(), ready_tx).await
        });
        let channel = Arc::new(Self {
            state,
            ended,
            task: tokio::sync::Mutex::new(Some(task)),
            failure: Mutex::new(None),
        });
        if !matches!(
            tokio::time::timeout(Duration::from_secs(10), ready_rx).await,
            Ok(Ok(()))
        ) {
            channel.close().await?;
            return Err(RuntimeError::Network);
        }
        Ok(channel)
    }
    pub async fn associate(&self, request: &str) -> Result<(), RuntimeError> {
        self.state
            .send(serde_json::json!({"v":1,"kind":"association","requestId":request}).to_string())
            .await
    }
    pub async fn closed(&self) {
        self.ended.cancelled().await
    }
    pub async fn close(&self) -> Result<(), RuntimeError> {
        self.state.stop.cancel();
        if let Some(error) = *self.failure.lock().unwrap() {
            return Err(error);
        }
        let mut task = self.task.lock().await;
        if let Some(work) = task.as_mut() {
            let result = tokio::time::timeout(Duration::from_secs(20), work)
                .await
                .map_err(|_| RuntimeError::Network)?;
            task.take();
            let result = result.map_err(|_| RuntimeError::Network).map(|_| ());
            if let Err(error) = result {
                *self.failure.lock().unwrap() = Some(error);
                return Err(error);
            }
        }
        Ok(())
    }
}
impl Drop for Channel {
    fn drop(&mut self) {
        self.state.stop.cancel();
    }
}
impl State {
    async fn send(&self, raw: String) -> Result<(), RuntimeError> {
        let frame = wire::decode_frame(&raw, LIMIT)?.canonical_json();
        tokio::select! {_=self.stop.cancelled()=>Err(RuntimeError::Network),result=tokio::time::timeout(Duration::from_secs(10),self.out.send(frame))=>result.map_err(|_|RuntimeError::Network)?.map_err(|_|RuntimeError::Network)}
    }
    async fn callback(
        self: Arc<Self>,
        parent: String,
        callback: Callback,
    ) -> Result<String, RuntimeError> {
        if self.callback_count.fetch_add(1, Ordering::SeqCst) >= 4096 {
            self.stop.cancel();
            return Err(RuntimeError::Unavailable);
        }
        let id = unique();
        let (reply, receive) = oneshot::channel();
        {
            let mut pending = self.callbacks.lock().unwrap();
            if pending.len() >= 32 {
                return Err(RuntimeError::Unavailable);
            }
            pending.insert(
                id.clone(),
                CallbackPending {
                    parent: parent.clone(),
                    reply,
                },
            );
        }
        let mut guard = CallbackGuard {
            state: self.clone(),
            id: id.clone(),
            parent: parent.clone(),
            armed: true,
        };
        let frame=format!("{{\"v\":1,\"kind\":\"callback\",\"id\":\"{id}\",\"parent\":{},\"generation\":{},\"method\":{},\"params\":{}}}",quoted(&parent),quoted(&self.generation),quoted(&callback.method),callback.params);
        self.send(frame).await?;
        let result = tokio::select! {_=callback.stop.cancelled()=>Err(RuntimeError::Cancelled),_=self.stop.cancelled()=>Err(RuntimeError::Network),result=receive=>result.map_err(|_|RuntimeError::Network)?};
        if result.is_ok() {
            guard.armed = false;
        }
        result
    }
}
struct CallbackGuard {
    state: Arc<State>,
    id: String,
    parent: String,
    armed: bool,
}
impl Drop for CallbackGuard {
    fn drop(&mut self) {
        self.state.callbacks.lock().unwrap().remove(&self.id);
        if self.armed {
            let raw=serde_json::json!({"v":1,"kind":"callback-cancel","id":self.id,"parent":self.parent,"generation":self.state.generation}).to_string();
            let _ = self.state.out.try_send(raw);
        }
    }
}
fn quoted(text: &str) -> String {
    serde_json::to_string(text).expect("string JSON")
}
async fn receive(socket: &mut Socket) -> Result<wire::AdmittedFrame, RuntimeError> {
    loop {
        match socket.next().await {
            Some(Ok(Message::Text(text))) => return wire::decode_frame(&text, LIMIT),
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            _ => return Err(RuntimeError::Network),
        }
    }
}
async fn write(
    socket: &mut Socket,
    raw: String,
    stop: &CancellationToken,
) -> Result<(), RuntimeError> {
    if raw.len() > LIMIT {
        return Err(RuntimeError::TooLarge);
    }
    tokio::select! {_=stop.cancelled()=>Err(RuntimeError::Cancelled),result=tokio::time::timeout(Duration::from_secs(10),socket.send(Message::Text(raw.into())))=>result.map_err(|_|RuntimeError::Network)?.map_err(|_|RuntimeError::Network)}
}
fn stage(catalogs: &mut Catalogs, raw: String) -> Result<String, RuntimeError> {
    let frame = wire::decode_frame(&raw, LIMIT)?;
    let revision = frame
        .string_field("revision")
        .ok_or(RuntimeError::Network)?
        .to_owned();
    let fingerprint = frame.catalog_fingerprint()?;
    if let Some(known) = catalogs.history.get(&revision) {
        if *known != fingerprint || !catalogs.retained.contains_key(&revision) {
            return Err(RuntimeError::Network);
        }
    } else {
        if catalogs.history.len() >= 4096 {
            return Err(RuntimeError::Unavailable);
        }
        catalogs.history.insert(revision.clone(), fingerprint);
    }
    if !catalogs.retained.contains_key(&revision) {
        if catalogs.retained.len() >= 64 {
            let old = catalogs.order.pop_front().ok_or(RuntimeError::Network)?;
            if catalogs.pending.contains_key(&old) {
                return Err(RuntimeError::Unavailable);
            }
            catalogs.retained.remove(&old);
        }
        catalogs.order.push_back(revision.clone());
        catalogs.retained.insert(
            revision.clone(),
            RetainedCatalog {
                raw: frame.canonical_json(),
                accepted: false,
            },
        );
    }
    catalogs
        .pending
        .insert(revision, Instant::now() + Duration::from_secs(10));
    Ok(frame.canonical_json())
}
fn failure(id: &str, generation: &str, code: &str) -> String {
    serde_json::json!({"v":1,"kind":"failure","id":id,"generation":generation,"code":code,"message":"Local MCP invocation unavailable or interrupted"}).to_string()
}
async fn run(
    mut socket: Socket,
    mut outgoing: mpsc::Receiver<String>,
    state: Arc<State>,
    ready: oneshot::Sender<()>,
) -> Result<(), RuntimeError> {
    let mut catalogs = Catalogs::default();
    let mut updates = state.pool.subscribe();
    let initial = stage(&mut catalogs, updates.borrow_and_update().clone())?;
    write(&mut socket, initial, &state.stop).await?;
    let mut ready = Some(ready);
    let mut ledger = HashMap::<String, Invocation>::new();
    let mut jobs = JoinSet::<(String, String)>::new();
    let mut heartbeat = tokio::time::interval_at(
        Instant::now() + Duration::from_secs(15),
        Duration::from_secs(15),
    );
    let mut clock = tokio::time::interval(Duration::from_millis(100));
    let mut pong = None;
    let result = loop {
        tokio::select! {
            _=state.stop.cancelled()=>break Ok(()),
            _=clock.tick()=>{if catalogs.pending.values().any(|deadline|*deadline<=Instant::now())||pong.is_some_and(|deadline|deadline<=Instant::now()){break Err(RuntimeError::Network);}},
            _=heartbeat.tick()=>{if pong.is_none(){if let Err(error)=write(&mut socket,r#"{"v":1,"kind":"ping"}"#.into(),&state.stop).await{break Err(error);}pong=Some(Instant::now()+Duration::from_secs(10));}},
            changed=updates.changed()=>{
                if changed.is_err(){break Ok(());}let raw=updates.borrow_and_update().clone();
                let raw=match stage(&mut catalogs,raw){Ok(raw)=>raw,Err(error)=>break Err(error)};
                if let Err(error)=write(&mut socket,raw,&state.stop).await{break Err(error);}
            },
            next=outgoing.recv()=>{let Some(raw)=next else{break Ok(())};if let Err(error)=write(&mut socket,raw,&state.stop).await{break Err(error);}},
            done=jobs.join_next(),if !jobs.is_empty()=>{
                let Some(Ok((id,reply)))=done else{break Err(RuntimeError::Network)};
                if let Some(record)=ledger.get_mut(&id){record.reply=Some(reply.clone());}
                if let Err(error)=write(&mut socket,reply,&state.stop).await{break Err(error);}
            },
            frame=socket.next()=>{
                let frame=match frame{Some(Ok(Message::Text(text)))=>match wire::decode_frame(&text,LIMIT){Ok(frame)=>frame,Err(error)=>break Err(error)},Some(Ok(Message::Ping(_)|Message::Pong(_)))=>continue,Some(Ok(Message::Close(_)))|None=>break Ok(()),_=>break Err(RuntimeError::Network)};
                if frame.string_field("generation").is_some_and(|generation|generation!=state.generation){break Err(RuntimeError::Network);}
                match frame.string_field("kind"){
                    Some("ping")=>{if let Err(error)=write(&mut socket,r#"{"v":1,"kind":"pong"}"#.into(),&state.stop).await{break Err(error);}},
                    Some("pong")=>pong=None,
                    Some("catalog-accepted")=>{
                        let revision=frame.string_field("revision").unwrap().to_owned();
                        if catalogs.acknowledge(&revision){if let Some(ready)=ready.take(){let _=ready.send(());}}
                    },
                    Some("catalog-rejected")=>break Err(RuntimeError::Network),
                    Some("callback-result"|"callback-failure"|"callback-cancel")=>{
                        let id=frame.string_field("id").unwrap();let parent=frame.string_field("parent").unwrap();
                        let pending={let mut pending=state.callbacks.lock().unwrap();if pending.get(id).is_some_and(|record|record.parent!=parent){break Err(RuntimeError::Network);}pending.remove(id)};
                        if let Some(pending)=pending{let response=if frame.string_field("kind")==Some("callback-result"){frame.json_field("response").ok_or(RuntimeError::Downstream)}else{Err(RuntimeError::Cancelled)};let _=pending.reply.send(response);}
                    },
                    Some("cancel")=>{if let Some(record)=ledger.get(frame.string_field("id").unwrap()){if record.reply.is_none(){record.stop.cancel();}}},
                    Some("invoke")=>{
                        let id=frame.string_field("id").unwrap().to_owned();let raw=frame.canonical_json();let fingerprint=format!("{:x}",Sha256::digest(raw.as_bytes()));
                        if let Some(record)=ledger.get(&id){
                            if record.fingerprint!=fingerprint{break Err(RuntimeError::Network);}
                            if let Some(reply)=&record.reply{if let Err(error)=write(&mut socket,reply.clone(),&state.stop).await{break Err(error);}}
                            continue;
                        }
                        if ledger.len()>=4096{break Err(RuntimeError::Unavailable);}
                        let stop=state.stop.child_token();let revision=frame.string_field("revision").unwrap();
                        let pin=catalogs.confirmed(revision).and_then(|catalog|Pool::pin(catalog,frame.string_field("service").unwrap(),&frame.json_field("name").unwrap()).ok());
                        if jobs.len()>=32||pin.as_ref().is_none_or(|pin|!state.pool.matches(pin)){
                            let reply=failure(&id,&state.generation,"unavailable");ledger.insert(id,Invocation{fingerprint,stop,reply:Some(reply.clone())});if let Err(error)=write(&mut socket,reply,&state.stop).await{break Err(error);}continue;
                        }
                        ledger.insert(id.clone(),Invocation{fingerprint,stop:stop.clone(),reply:None});
                        let task_state=state.clone();let generation=state.generation.clone();let args=frame.json_field("args").unwrap();
                        let timeout=serde_json::from_str::<u64>(&frame.json_field("timeoutMs").unwrap()).unwrap();
                        jobs.spawn(async move{
                            let callback_state=task_state.clone();let parent=id.clone();let handler:Handler=Arc::new(move|request|callback_state.clone().callback(parent.clone(),request).boxed());
                            let pin=pin.unwrap();let result=task_state.pool.call(&pin,&args,handler,stop.clone());tokio::pin!(result);
                            let result=tokio::select!{result=&mut result=>result,_=tokio::time::sleep(Duration::from_millis(timeout))=>{stop.cancel();result.await}};
                            let reply=match result{Ok(result)=>{let reply=format!("{{\"v\":1,\"kind\":\"result\",\"id\":{},\"generation\":{},\"result\":{result}}}",quoted(&id),quoted(&generation));wire::decode_frame(&reply,LIMIT).map(|frame|frame.canonical_json()).unwrap_or_else(|_|failure(&id,&generation,"failed"))},Err(error)=>failure(&id,&generation,if stop.is_cancelled()||error==RuntimeError::Unknown{"unknown"}else if error==RuntimeError::Unavailable{"unavailable"}else{"failed"})};(id,reply)
                        });
                    },
                    Some("callback")=>{let raw=serde_json::json!({"v":1,"kind":"callback-failure","id":frame.string_field("id"),"parent":frame.string_field("parent"),"generation":state.generation,"code":"unsupported"}).to_string();if let Err(error)=write(&mut socket,raw,&state.stop).await{break Err(error);}},
                    _=>break Err(RuntimeError::Network),
                }
            }
        }
    };
    state.stop.cancel();
    for record in ledger.values() {
        record.stop.cancel();
    }
    for (_, pending) in state.callbacks.lock().unwrap().drain() {
        let _ = pending.reply.send(Err(RuntimeError::Network));
    }
    outgoing.close();
    while jobs.join_next().await.is_some() {}
    let _ = tokio::time::timeout(Duration::from_secs(1), socket.close(None)).await;
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_retained_catalog_requires_its_own_acknowledgement() {
        let mut catalogs = Catalogs::default();
        let frame = |revision: &str| {
            serde_json::json!({"v":1,"kind":"catalog","revision":revision,"services":[],"tools":[]})
                .to_string()
        };
        stage(&mut catalogs, frame("first")).unwrap();
        assert!(catalogs.confirmed("first").is_none());
        assert!(catalogs.acknowledge("first"));
        stage(&mut catalogs, frame("second")).unwrap();
        assert!(!catalogs.acknowledge("unknown"));
        assert!(catalogs.confirmed("first").is_some());
        assert!(catalogs.confirmed("second").is_none());
        assert!(catalogs.acknowledge("second"));
        stage(&mut catalogs, frame("first")).unwrap();
        assert!(catalogs.confirmed("first").is_some());
        assert!(catalogs.confirmed("second").is_some());
    }
    #[tokio::test]
    async fn forwards_catalog_changes_during_the_initial_write() {
        use tokio::io::{duplex, AsyncBufReadExt, BufReader};
        use tokio_tungstenite::{tungstenite::protocol::Role, WebSocketStream};

        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let config = serde_json::json!({
            "service":"fixture", "transport":"stdio",
            "command":std::env::var("MCP_PROXY_TEST_NODE").unwrap_or_else(|_| "node".into()),
            "args":[root.join("tests/local/fixtures/files.mjs")], "cwd":root, "roots":[root], "env":{}
        });
        let pool = Pool::open(&[config], Default::default(), vec![])
            .await
            .unwrap();
        let (client, server) = duplex(1);
        let socket = Socket::from_raw_socket(Box::new(client), Role::Client, None).await;
        let stop = CancellationToken::new();
        let (out, rx) = mpsc::channel(1);
        let state = Arc::new(State {
            generation: "test".into(),
            stop: stop.clone(),
            out,
            callbacks: Mutex::new(HashMap::new()),
            callback_count: AtomicUsize::new(0),
            pool: pool.clone(),
        });
        let (ready, _ready_rx) = oneshot::channel();
        let task = tokio::spawn(run(socket, rx, state, ready));
        let mut reader = BufReader::new(server);
        // One byte is enough to observe the initial write while keeping it blocked.
        reader.fill_buf().await.unwrap();
        pool.remove("fixture").await.unwrap();
        let mut peer = WebSocketStream::from_raw_socket(reader, Role::Server, None).await;
        let initial = peer.next().await.unwrap().unwrap().into_text().unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&initial).unwrap()["services"][0]["service"],
            "fixture"
        );
        let update = tokio::time::timeout(Duration::from_secs(2), peer.next()).await;
        stop.cancel();
        task.await.unwrap().unwrap();
        pool.close().await.unwrap();
        let update = update
            .expect("missing catalog change")
            .unwrap()
            .unwrap()
            .into_text()
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&update).unwrap()["services"],
            serde_json::json!([])
        );
    }

    #[tokio::test]
    async fn configured_dsh_interop_fixture() {
        let Ok(origins) = std::env::var("MCP_PROXY_NATIVE_DSH_ORIGINS") else {
            return;
        };
        let origins: Vec<String> = serde_json::from_str(&origins).unwrap();
        for origin in &origins {
            assert_eq!(
                url::Url::parse(origin).unwrap().host_str(),
                Some("127.0.0.1")
            );
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let configs=["fixture-first","fixture-second"].into_iter().map(|alias|serde_json::json!({"service":alias,"transport":"stdio","command":std::env::var("MCP_PROXY_TEST_NODE").unwrap_or_else(|_|"node".into()),"args":[root.join("tests/local/fixtures/files.mjs")],"cwd":root,"roots":[root],"env":{}})).collect::<Vec<_>>();
        let pool = Pool::open(&configs, Default::default(), vec![])
            .await
            .unwrap();
        let identity = Arc::new(InstallationIdentity::generate().unwrap());
        let ca = root.join("tests/runtime/fixtures/native-ca.pem");
        let stop = CancellationToken::new();
        let mut channels = Vec::new();
        for (index, origin) in origins.into_iter().enumerate() {
            let server = serde_json::json!({"id":format!("fixture-{index}"),"origin":origin,"mode":"device","identityRef":"FIXTURE_KEY","enabled":true,"caFile":ca});
            let channel = Channel::open(
                &server,
                identity.clone(),
                format!("Device {}", identity.endpoint_id()),
                pool.clone(),
                stop.child_token(),
            )
            .await
            .unwrap();
            channel.associate(&"a".repeat(43)).await.unwrap();
            channels.push(channel);
        }
        for channel in channels {
            tokio::time::timeout(std::time::Duration::from_secs(15), channel.closed())
                .await
                .unwrap();
            channel.close().await.unwrap();
        }
        pool.close().await.unwrap();
    }
}
